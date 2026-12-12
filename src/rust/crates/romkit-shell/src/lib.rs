//! Ventana nativa común (WebView2) para las aplicaciones ROMKit.
//!
//! La página HTML se carga desde memoria y habla con Rust por IPC:
//! - JS → Rust: `window.ipc.postMessage(JSON.stringify({id, cmd, ...}))`.
//! - Rust → JS: `window.reply(id, valor)` y `window.onEvent(nombre, valor)`.
//!
//! El manejador corre en el hilo de la ventana (puede abrir diálogos). Para trabajos
//! largos, se lleva un [`Responder`] a otro hilo y responde desde allí.
//! Al cerrar la ventana se llama a `window.onCloseRequested()`; la página confirma
//! con la orden `__close` (por ejemplo, tras preguntar por cambios sin guardar).

use serde_json::Value;
use std::path::PathBuf;

pub use serde_json;

/// Configuración de una aplicación.
pub struct App {
    pub title: String,
    /// Recurso del icono incrustado por `winresource` (normalmente 1).
    pub icon_resource: u16,
    pub size: (f64, f64),
    pub min_size: (f64, f64),
    pub html: String,
    /// Carpeta bajo `%LOCALAPPDATA%` para los datos de WebView2.
    pub data_folder: &'static str,
    /// Con `Some`, escribe un informe al cargar la página y sale.
    pub smoke: Option<PathBuf>,
}

/// Escribe en JS desde cualquier hilo.
#[derive(Clone)]
pub struct Responder {
    #[cfg(windows)]
    proxy: tao::event_loop::EventLoopProxy<imp::UserEvent>,
    id: u64,
}

impl Responder {
    pub fn id(&self) -> u64 {
        self.id
    }

    fn eval(&self, _script: String) {
        #[cfg(windows)]
        let _ = self.proxy.send_event(imp::UserEvent::Eval(_script));
    }

    /// Responde a la orden que originó este `Responder`.
    pub fn reply(&self, value: Value) {
        self.eval(format!("window.reply({},{})", self.id, value));
    }

    /// Emite un evento (por ejemplo, progreso de una tarea).
    pub fn event(&self, name: &str, value: Value) {
        self.eval(format!(
            "window.onEvent({},{})",
            Value::String(name.into()),
            value
        ));
    }

    /// Cambia el título de la ventana.
    pub fn set_title(&self, _title: &str) {
        #[cfg(windows)]
        let _ = self
            .proxy
            .send_event(imp::UserEvent::Title(_title.to_owned()));
    }

    /// Cierra la ventana y termina el bucle.
    pub fn close(&self) {
        #[cfg(windows)]
        let _ = self.proxy.send_event(imp::UserEvent::Close);
    }
}

/// Lo que recibe el manejador de órdenes.
pub struct Request<'a> {
    pub cmd: String,
    pub body: Value,
    pub responder: Responder,
    #[cfg(windows)]
    pub window: &'a tao::window::Window,
    #[cfg(not(windows))]
    pub window: std::marker::PhantomData<&'a ()>,
}

/// Resultado del manejador: responder ya o más tarde (desde otro hilo).
pub enum Outcome {
    Reply(Value),
    Pending,
}

impl From<Result<Value, String>> for Outcome {
    fn from(result: Result<Value, String>) -> Self {
        Outcome::Reply(result.unwrap_or_else(|e| serde_json::json!({ "error": e })))
    }
}

/// CSS común de Studio y Translator.
pub const COMMON_CSS: &str = include_str!("../ui/common.css");
/// IPC (`call`, `listen`), utilidades DOM y diálogos (`ask`).
pub const COMMON_JS: &str = include_str!("../ui/common.js");

/// Icono SVG de `src/rust/assets`.
pub fn icon(name: &str) -> &'static str {
    match name {
        "apply" => include_str!("../../../assets/apply.svg"),
        "check" => include_str!("../../../assets/check.svg"),
        "close" => include_str!("../../../assets/close.svg"),
        "copy" => include_str!("../../../assets/copy.svg"),
        "exit" => include_str!("../../../assets/exit.svg"),
        "export-text" => include_str!("../../../assets/export-text.svg"),
        "extract" => include_str!("../../../assets/extract.svg"),
        "import-translation" => {
            include_str!("../../../assets/import-translation.svg")
        }
        "info" => include_str!("../../../assets/info.svg"),
        "mark" => include_str!("../../../assets/mark.svg"),
        "open-project" => include_str!("../../../assets/open-project.svg"),
        "open-rom" => include_str!("../../../assets/open-rom.svg"),
        "remove" => include_str!("../../../assets/remove.svg"),
        "restore" => include_str!("../../../assets/restore.svg"),
        "save" => include_str!("../../../assets/save.svg"),
        "search-images" => include_str!("../../../assets/search-images.svg"),
        "search-text" => include_str!("../../../assets/search-text.svg"),
        "special-characters" => {
            include_str!("../../../assets/special-characters.svg")
        }
        "studio" => include_str!("../../../assets/studio.svg"),
        "suggest" => include_str!("../../../assets/suggest.svg"),
        "translator" => include_str!("../../../assets/translator.svg"),
        "unmark" => include_str!("../../../assets/unmark.svg"),
        "validate" => include_str!("../../../assets/validate.svg"),
        _ => "",
    }
}

/// Compone una página: sustituye `{{css}}`, `{{js}}` y `{{icon:nombre}}`.
pub fn page(template: &str) -> String {
    let mut out = template
        .replace("{{css}}", COMMON_CSS)
        .replace("{{js}}", COMMON_JS);
    while let Some(start) = out.find("{{icon:") {
        let end = start
            + out[start..]
                .find("}}")
                .expect("marcador de icono sin cerrar");
        let name = out[start + 7..end].to_owned();
        let svg = icon(&name);
        assert!(!svg.is_empty(), "icono desconocido: {name}");
        out.replace_range(start..end + 2, svg);
    }
    out
}

/// Muestra un error en un diálogo nativo (o por consola fuera de Windows).
pub fn error_dialog(title: &str, message: &str) {
    eprintln!("{message}");
    #[cfg(windows)]
    {
        let _ = rfd::MessageDialog::new()
            .set_title(title)
            .set_level(rfd::MessageLevel::Error)
            .set_description(message)
            .show();
    }
    #[cfg(not(windows))]
    let _ = title;
}

/// En release (subsistema `windows`) no hay consola: usa la del padre o crea una.
pub fn attach_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process: u32) -> i32;
            fn AllocConsole() -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: llamadas sin punteros; si fallan, la salida se pierde sin más.
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                AllocConsole();
            }
        }
    }
}

#[cfg(windows)]
pub use imp::run;

#[cfg(not(windows))]
pub fn run<F>(_app: App, _handler: F) -> Result<(), String>
where
    F: FnMut(Request<'_>) -> Outcome + 'static,
{
    Err("La ventana solo está disponible en Windows".into())
}

#[cfg(windows)]
mod imp {
    use super::{App, Outcome, Request, Responder};
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use tao::dpi::LogicalSize;
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::platform::windows::IconExtWindows;
    use tao::window::{Icon, WindowBuilder};
    use wry::{PageLoadEvent, WebContext, WebViewBuilder};

    const SMOKE_TIMEOUT: Duration = Duration::from_secs(30);

    pub enum UserEvent {
        Request(String),
        Eval(String),
        Title(String),
        Loaded,
        Close,
    }

    fn data_dir(folder: &str) -> PathBuf {
        let local = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"));
        PathBuf::from(local.unwrap_or_default())
            .join(folder)
            .join("WebView2")
    }

    /// Abre la ventana y atiende órdenes hasta que se cierre.
    pub fn run<F>(app: App, mut handler: F) -> Result<(), String>
    where
        F: FnMut(Request<'_>) -> Outcome + 'static,
    {
        let version =
            wry::webview_version().map_err(|e| format!("WebView2 no está disponible: {e}"))?;
        let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
        let window = WindowBuilder::new()
            .with_title(&app.title)
            .with_inner_size(LogicalSize::new(app.size.0, app.size.1))
            .with_min_inner_size(LogicalSize::new(app.min_size.0, app.min_size.1))
            .with_window_icon(Icon::from_resource(app.icon_resource, None).ok())
            .build(&event_loop)
            .map_err(|e| format!("No se pudo crear la ventana: {e}"))?;
        let (requests, loaded) = (event_loop.create_proxy(), event_loop.create_proxy());
        let proxy = event_loop.create_proxy();
        let mut context = WebContext::new(Some(data_dir(app.data_folder)));
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            .with_html(&app.html)
            .with_ipc_handler(move |request| {
                let _ = requests.send_event(UserEvent::Request(request.into_body()));
            })
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = loaded.send_event(UserEvent::Loaded);
                }
            })
            // La página no puede navegar a ningún otro sitio.
            .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:"))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .build(&window)
            .map_err(|e| format!("No se pudo iniciar WebView2: {e}"))?;

        let smoke = app.smoke;
        let deadline = Instant::now() + SMOKE_TIMEOUT;
        event_loop.run(move |event, _, control_flow| {
            let _ = &context;
            *control_flow = if smoke.is_some() { ControlFlow::WaitUntil(deadline) } else { ControlFlow::Wait };
            match event {
                Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                    if smoke.is_some() {
                        *control_flow = ControlFlow::Exit;
                    } else {
                        // La página decide (cambios sin guardar, tareas en curso).
                        let _ = webview.evaluate_script(
                            "window.onCloseRequested ? window.onCloseRequested() : window.ipc.postMessage('{\"id\":0,\"cmd\":\"__close\"}')",
                        );
                    }
                }
                Event::UserEvent(UserEvent::Close) => *control_flow = ControlFlow::Exit,
                Event::UserEvent(UserEvent::Eval(script)) => {
                    let _ = webview.evaluate_script(&script);
                }
                Event::UserEvent(UserEvent::Title(title)) => window.set_title(&title),
                Event::UserEvent(UserEvent::Request(body)) => {
                    let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let id = body["id"].as_u64().unwrap_or(0);
                    let cmd = body["cmd"].as_str().unwrap_or_default().to_owned();
                    if cmd == "__close" {
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                    let responder = Responder { proxy: proxy.clone(), id };
                    let request = Request { cmd, body, responder: responder.clone(), window: &window };
                    match handler(request) {
                        Outcome::Reply(value) => responder.reply(value),
                        Outcome::Pending => {}
                    }
                }
                Event::UserEvent(UserEvent::Loaded) => {
                    if let Some(report) = &smoke {
                        let ready = window.is_visible();
                        let body = json!({"ready": ready, "title": window.title(), "platform": "windows", "webview2": version});
                        let written = std::fs::write(report, body.to_string()).is_ok();
                        *control_flow = ControlFlow::ExitWithCode(if ready && written { 0 } else { 1 });
                    }
                }
                Event::NewEvents(StartCause::ResumeTimeReached { .. }) if smoke.is_some() => {
                    eprintln!("La interfaz no terminó de cargar a tiempo");
                    *control_flow = ControlFlow::ExitWithCode(1);
                }
                _ => {}
            }
        })
    }
}
