//! `migrate_covers()`: copia las carátulas de todos los sistemas a otro frontend.

use crate::export::{
    atomic_write, backup_path, image_extension, is_image_name, Export, FRONTENDS, SYSTEMS,
};
use crate::pypath;
use crate::xml::{self, Element};
use romkit_core::pyunicode::casefold;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Imagen más grande que se copia (64 MiB).
pub const MAX_IMAGE: u64 = 64 * 1024 * 1024;
/// Archivos que se recorren como máximo en la carpeta de un sistema.
pub const MAX_ENTRIES: usize = 200_000;
const MAX_DEPTH: usize = 32;

/// Resultado, con las mismas claves que el `dict` de Base.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Migration {
    pub total: usize,
    pub systems: usize,
    pub copied: usize,
    pub existing: usize,
    pub processed: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
    pub unlinked: usize,
}

fn alias_key(s: &str) -> String {
    casefold(s)
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

/// `migration_system()`: nombre de la carpeta del sistema en el frontend de destino.
pub fn migration_system(folder: &str, frontend: &str) -> String {
    let mut aliases: HashMap<String, &str> = [
        ("ps1", "PS"),
        ("playstation", "PS"),
        ("playstation1", "PS"),
        ("genesis", "MD"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), *v))
    .collect();
    for (tag, name, system) in SYSTEMS {
        for alias in [tag, name, system] {
            aliases.insert(alias_key(alias), tag);
        }
    }
    match aliases.get(&alias_key(folder)) {
        Some(tag) if frontend == "Cannoli" => tag.to_string(),
        Some(tag) => SYSTEMS
            .iter()
            .find(|(t, _, _)| t == tag)
            .unwrap()
            .2
            .to_string(),
        None => folder.to_owned(),
    }
}

/// Ruta relativa a la carpeta de imágenes (componentes).
#[derive(Clone, Debug)]
struct Rel(Vec<String>);

impl Rel {
    /// `str(Path)` en Windows.
    fn display(&self) -> String {
        self.0.join("\\")
    }
    /// Igualdad de `WindowsPath`: sin distinguir mayúsculas.
    fn key(&self) -> String {
        self.display().to_lowercase()
    }
    fn name(&self) -> &str {
        self.0.last().map_or("", String::as_str)
    }
}

/// `dict` de Base con claves `Path` de Windows: orden de inserción y claves sin mayúsculas.
#[derive(Default)]
struct Images(Vec<(Rel, PathBuf)>);

impl Images {
    fn position(&self, rel: &Rel) -> Option<usize> {
        let key = rel.key();
        self.0.iter().position(|(r, _)| r.key() == key)
    }
    fn insert(&mut self, rel: Rel, path: PathBuf) {
        match self.position(&rel) {
            Some(i) => self.0[i].1 = path,
            None => self.0.push((rel, path)),
        }
    }
    fn pop(&mut self, rel: &Rel) {
        if let Some(i) = self.position(rel) {
            self.0.remove(i);
        }
    }
}

/// `Path.resolve()`: canónica si existe; si no, la parte existente más la restante.
fn resolve(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.clone();
    let mut rest = Vec::new();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            let mut out = canonical;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (
            existing.file_name().map(|n| n.to_owned()),
            existing.parent(),
        ) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => return absolute,
        }
    }
}

fn same(a: &Path, b: &Path) -> bool {
    pypath::display(&resolve(a)).to_lowercase() == pypath::display(&resolve(b)).to_lowercase()
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Subcarpetas (sin enlaces simbólicos).
fn subfolders(dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !is_link(&path) && path.is_dir() {
            out.push(pypath::file_name(&path));
        }
    }
    Ok(out)
}

/// `sorted(directory.rglob("*"))` filtrado a imágenes, sin seguir enlaces.
fn scan(directory: &Path) -> Result<Images, String> {
    let mut found: Vec<Vec<String>> = Vec::new();
    let mut stack = vec![(directory.to_path_buf(), Vec::<String>::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if is_link(&path) {
                continue;
            }
            let name = pypath::file_name(&path);
            let mut rel = prefix.clone();
            rel.push(name.clone());
            if path.is_dir() {
                if rel.len() < MAX_DEPTH {
                    stack.push((path, rel));
                }
            } else if path.is_file() && is_image_name(&name) {
                found.push(rel);
                if found.len() > MAX_ENTRIES {
                    return Err(format!(
                        "Más de {MAX_ENTRIES} imágenes en {}",
                        pypath::display(directory)
                    ));
                }
            }
        }
    }
    // Orden de `WindowsPath`: componentes en minúsculas.
    found.sort_by_cached_key(|rel| rel.iter().map(|p| p.to_lowercase()).collect::<Vec<_>>());
    let mut images = Images::default();
    for rel in found {
        let path = rel
            .iter()
            .fold(directory.to_path_buf(), |p, part| p.join(part));
        images.0.push((Rel(rel), path));
    }
    Ok(images)
}

fn read_image(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_IMAGE + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_IMAGE {
        return Err("La imagen supera el tamaño máximo (64 MiB)".into());
    }
    Ok(data)
}

struct Plan {
    folder: String,
    destination: Export,
    images: Images,
    games: Vec<Element>,
}

fn with_source_json(path: &Path) -> PathBuf {
    path.with_file_name(format!("{}.source.json", pypath::file_name(path)))
}

/// Lee el `gamelist.xml` de origen: juegos y carátulas que enlaza.
fn source_games(
    xml: &Path,
    directory: &Path,
    root: &Path,
    images: &mut Images,
    errors: &mut Vec<String>,
    folder: &str,
) -> Result<Vec<Element>, String> {
    let tree = xml::parse_file(xml)?;
    if tree.tag != "gameList" {
        return Err("El XML no es un gameList".into());
    }
    let parent = xml.parent().unwrap_or(Path::new(""));
    let root = resolve(root);
    let mut games = Vec::new();
    for game in tree.findall("game") {
        let path = game.findtext("path").unwrap_or("");
        let image_path = game.findtext("image").unwrap_or("");
        if !path.is_empty() && !image_path.is_empty() {
            let image_text = image_path.replace('\\', "/");
            let image = if pypath::is_absolute(&image_text) {
                PathBuf::from(&image_text)
            } else {
                parent.join(&image_text)
            };
            if image.is_file() && !is_link(&image) {
                let resolved = resolve(&image);
                // Más estricto que Base: no copia archivos de fuera de la raíz del origen.
                if !resolved.starts_with(&root) {
                    errors.push(format!(
                        "{folder}/gamelist.xml: imagen fuera del origen: {image_path}"
                    ));
                } else {
                    let rom_stem = pypath::stem(pypath::name(&path.replace('\\', "/"))).to_owned();
                    let suffix = pypath::suffix(pypath::name(&image_text)).to_lowercase();
                    let relative = Rel(vec![format!("{rom_stem}{suffix}")]);
                    if let Ok(original) = resolved.strip_prefix(resolve(directory)) {
                        let original = Rel(original
                            .iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect());
                        if original.key() != relative.key() {
                            images.pop(&original);
                        }
                    }
                    images.insert(relative, image);
                }
            }
        }
        games.push(game.clone());
    }
    Ok(games)
}

fn path_key(path: &str) -> String {
    let value = path.replace('\\', "/");
    value.strip_prefix("./").map(str::to_owned).unwrap_or(value)
}

/// Une los juegos del origen al listado de destino y enlaza las carátulas.
fn merge(
    plan: &Plan,
    target_frontend: &str,
    imported: &[(Rel, PathBuf)],
    result: &mut Migration,
) -> Result<(), String> {
    let Some(xml) = plan.destination.xml_path() else {
        return Ok(());
    };
    if imported.is_empty() {
        return Ok(());
    }
    let mut tree = if xml.exists() {
        xml::parse_file(&xml)?
    } else {
        Element::new("gameList")
    };
    if tree.tag != "gameList" {
        return Err("El XML existente no es un gameList".into());
    }
    let mut changed = false;
    let mut known: HashMap<String, usize> = HashMap::new();
    for (i, g) in tree.children.iter().enumerate() {
        if g.tag == "game" {
            known.insert(path_key(g.findtext("path").unwrap_or("")), i);
        }
    }
    for original in &plan.games {
        let Some(path) = original.findtext("path").filter(|p| !p.is_empty()) else {
            continue;
        };
        let path = if pypath::is_absolute(path) {
            format!("./{}", pypath::name(path))
        } else {
            path.to_owned()
        };
        if known.contains_key(&path_key(&path)) {
            continue;
        }
        let mut game = xml::copy(original).map_err(|e| e.0)?;
        game.find_mut("path").unwrap().text = Some(path.clone());
        // Las rutas de otros medios pertenecen a la instalación de origen.
        for media in ["image", "thumbnail", "video", "marquee", "fanart", "manual"] {
            game.remove_first(media);
        }
        tree.children.push(game);
        known.insert(path_key(&path), tree.children.len() - 1);
        changed = true;
    }
    if target_frontend == "EmulationStation / RetroPie" {
        let directory = plan.destination.directory();
        let mut linked: HashSet<String> = HashSet::new();
        for game in tree.children.iter_mut().filter(|g| g.tag == "game") {
            let Some(path) = game.findtext("path").filter(|p| !p.is_empty()) else {
                continue;
            };
            let stem = casefold(pypath::stem(pypath::name(&path.replace('\\', "/"))));
            let output = imported
                .iter()
                .find(|(rel, _)| casefold(pypath::stem(rel.name())) == stem)
                .map(|(_, out)| out);
            if let Some(output) = output {
                let relative = output.strip_prefix(&directory).unwrap_or(output);
                let text = format!("./images/{}", pypath::posix(relative));
                match game.find_mut("image") {
                    Some(image) => image.text = Some(text),
                    None => game.sub_element("image").text = Some(text),
                }
                linked.insert(pypath::display(output).to_lowercase());
                changed = true;
            }
        }
        let outputs: HashSet<String> = imported
            .iter()
            .map(|(_, o)| pypath::display(o).to_lowercase())
            .collect();
        result.unlinked += outputs.difference(&linked).count();
    }
    if changed {
        let backup = backup_path(&xml);
        if xml.exists() && !backup.exists() {
            std::fs::copy(&xml, &backup).map_err(|e| e.to_string())?;
        }
        xml::indent(&mut tree);
        atomic_write(&xml, &xml::tostring(&tree))?;
    }
    Ok(())
}

/// Copia una imagen: la existente en el destino se respeta.
fn copy_one(
    destination: &Export,
    rel: &Rel,
    image: &Path,
    result: &mut Migration,
) -> Result<PathBuf, String> {
    let directory = rel.0[..rel.0.len() - 1]
        .iter()
        .fold(destination.directory(), |p, part| p.join(part));
    let wanted = casefold(pypath::stem(rel.name()));
    let mut existing = None;
    if directory.is_dir() {
        for entry in std::fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let name = pypath::file_name(&path);
            if path.is_file() && casefold(pypath::stem(&name)) == wanted && is_image_name(&name) {
                existing = Some(path);
                break;
            }
        }
    }
    if let Some(existing) = existing {
        result.existing += 1;
        return Ok(existing);
    }
    let output = directory.join(rel.name());
    let data = read_image(image)?;
    image_extension(&data)?;
    atomic_write(&output, &data)?;
    let provenance = with_source_json(image);
    if provenance.exists() {
        atomic_write(&with_source_json(&output), &read_image(&provenance)?)?;
    }
    result.copied += 1;
    Ok(output)
}

/// `migrate_covers()` de Base. `stop` se consulta antes de cada sistema e imagen.
pub fn migrate_covers(
    source_frontend: &str,
    source_root: &Path,
    target_frontend: &str,
    target_root: &Path,
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Migration, String> {
    if !FRONTENDS.contains(&source_frontend) || !FRONTENDS.contains(&target_frontend) {
        return Err("Selecciona un frontend válido.".into());
    }
    if source_frontend == target_frontend && same(source_root, target_root) {
        return Err("El origen y el destino de las carátulas son iguales.".into());
    }
    let base = match source_frontend {
        "Cannoli" => source_root.join("Art"),
        "ES-DE" => source_root.join("downloaded_media"),
        _ => source_root.to_path_buf(),
    };
    if !base.is_dir() {
        return Err(format!(
            "No se encuentra la carpeta del frontend: {}",
            pypath::display(&base)
        ));
    }
    let mut folders: Vec<String> = subfolders(&base)?;
    let gamelists = source_root.join("gamelists");
    if source_frontend == "ES-DE" && gamelists.is_dir() {
        folders.extend(subfolders(&gamelists)?);
    }
    folders.sort();
    folders.dedup();
    let mut result = Migration::default();
    let mut plans = Vec::new();
    for folder in folders {
        if stop() {
            result.cancelled = true;
            return Ok(result);
        }
        let source = Export::new(source_frontend, source_root, source_root, &folder, &folder);
        let target_folder = migration_system(&folder, target_frontend);
        let destination = Export::new(
            target_frontend,
            target_root,
            target_root,
            &target_folder,
            &target_folder,
        );
        let xml = source.xml_path().filter(|x| x.exists());
        if !source.directory().is_dir() && xml.is_none() {
            continue;
        }
        if same(&source.directory(), &destination.directory()) {
            return Err("El origen y el destino de las carátulas son iguales.".into());
        }
        let mut images = if source.directory().is_dir() {
            scan(&source.directory())?
        } else {
            Images::default()
        };
        let mut games = Vec::new();
        if let Some(xml) = xml {
            let mut notes = Vec::new();
            match source_games(
                &xml,
                &source.directory(),
                source_root,
                &mut images,
                &mut notes,
                &folder,
            ) {
                Ok(found) => games = found,
                Err(error) => result
                    .errors
                    .push(format!("{folder}/gamelist.xml: {error}")),
            }
            result.errors.extend(notes);
        }
        if !images.0.is_empty() {
            plans.push(Plan {
                folder,
                destination,
                images,
                games,
            });
        }
    }
    result.total = plans.iter().map(|p| p.images.0.len()).sum();
    result.systems = plans.len();
    if result.total == 0 {
        if !result.errors.is_empty() {
            return Ok(result);
        }
        return Err("No se encontraron carátulas en el frontend de origen.".into());
    }
    for plan in &plans {
        let mut imported: Vec<(Rel, PathBuf)> = Vec::new();
        for (rel, image) in &plan.images.0 {
            if stop() {
                result.cancelled = true;
                break;
            }
            match copy_one(&plan.destination, rel, image, &mut result) {
                Ok(output) => imported.push((rel.clone(), output)),
                Err(error) => {
                    result
                        .errors
                        .push(format!("{}/{}: {error}", plan.folder, rel.display()))
                }
            }
            result.processed += 1;
            progress(
                result.processed,
                result.total,
                &format!("{}/{}", plan.folder, rel.display()),
            );
        }
        if let Err(error) = merge(plan, target_frontend, &imported, &mut result) {
            result
                .errors
                .push(format!("{}/gamelist.xml: {error}", plan.folder));
        }
        if result.cancelled {
            break;
        }
    }
    Ok(result)
}
