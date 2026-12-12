//! Ventana nativa de Windows: muestra la interfaz local en WebView2.
//!
//! El servidor HTTP sigue siendo el mismo; la ventana solo sustituye al navegador.
//! Al cerrarla termina el proceso (y con él el servidor).

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::IconExtWindows;
use tao::window::{Icon, WindowBuilder};
use wry::{PageLoadEvent, WebContext, WebViewBuilder};

const TITLE: &str = "Gestor de ROMs";
/// Recurso del icono que `build.rs` incrusta con winresource.
const ICON_RESOURCE: u16 = 1;
const SMOKE_TIMEOUT: Duration = Duration::from_secs(30);

enum UserEvent {
    Focus,
    Loaded,
}

static PROXY: OnceLock<Mutex<EventLoopProxy<UserEvent>>> = OnceLock::new();

/// Trae la ventana al frente. Devuelve `false` si no hay ventana nativa abierta.
pub fn request_focus() -> bool {
    PROXY
        .get()
        .map(|p| p.lock().unwrap().send_event(UserEvent::Focus).is_ok())
        .unwrap_or(false)
}

/// Versión de WebView2, o el motivo por el que no está disponible.
pub fn webview_version() -> Result<String, String> {
    wry::webview_version().map_err(|e| e.to_string())
}

/// Carpeta de datos de WebView2. Sin ella, WebView2 la crearía junto al ejecutable.
fn data_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"));
    PathBuf::from(local.unwrap_or_default())
        .join("GestorRoms")
        .join("WebView2")
}

/// Abre la ventana y no vuelve salvo error al crearla.
/// Con `smoke`, escribe un informe cuando la página termina de cargar y sale.
pub fn run(url: &str, smoke: Option<PathBuf>) -> Result<Infallible, String> {
    let version = webview_version()?;
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1280.0, 860.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .with_window_icon(Icon::from_resource(ICON_RESOURCE, None).ok())
        .build(&event_loop)
        .map_err(|e| format!("No se pudo crear la ventana: {e}"))?;

    let proxy = event_loop.create_proxy();
    let loaded = proxy.clone();
    let mut context = WebContext::new(Some(data_dir()));
    let webview = WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, PageLoadEvent::Finished) {
                let _ = loaded.send_event(UserEvent::Loaded);
            }
        })
        .build(&window)
        .map_err(|e| format!("No se pudo iniciar WebView2: {e}"))?;
    let _ = PROXY.set(Mutex::new(proxy));

    let deadline = Instant::now() + SMOKE_TIMEOUT;
    event_loop.run(move |event, _, control_flow| {
        // Mantener vivos el contexto y la vista mientras dure el bucle.
        let _ = (&webview, &context);
        *control_flow = if smoke.is_some() {
            ControlFlow::WaitUntil(deadline)
        } else {
            ControlFlow::Wait
        };
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::Focus) => {
                window.set_minimized(false);
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(UserEvent::Loaded) => {
                if let Some(report) = &smoke {
                    let ready = window.is_visible();
                    let body = serde_json::json!({
                        "ready": ready,
                        "title": window.title(),
                        "platform": "windows",
                        "webview2": version,
                        "url": webview.url().unwrap_or_default(),
                    });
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
