//! Exportación de carátulas a Cannoli, EmulationStation / RetroPie y ES-DE.

use crate::pypath;
use crate::sources::Candidate;
use crate::urls::public_url;
use crate::xml::{self, Element};
use romkit_core::json::{dumps_indent, Ordered};
use std::path::{Path, PathBuf};

pub const FRONTENDS: [&str; 3] = ["Cannoli", "EmulationStation / RetroPie", "ES-DE"];

/// Etiqueta, nombre en Libretro y carpeta de EmulationStation/ES-DE.
pub const SYSTEMS: [(&str, &str, &str); 15] = [
    ("GBA", "Nintendo - Game Boy Advance", "gba"),
    ("GB", "Nintendo - Game Boy", "gb"),
    ("GBC", "Nintendo - Game Boy Color", "gbc"),
    ("NES", "Nintendo - Nintendo Entertainment System", "nes"),
    (
        "SNES",
        "Nintendo - Super Nintendo Entertainment System",
        "snes",
    ),
    ("N64", "Nintendo - Nintendo 64", "n64"),
    ("NDS", "Nintendo - Nintendo DS", "nds"),
    ("PS", "Sony - PlayStation", "psx"),
    ("PSP", "Sony - PlayStation Portable", "psp"),
    ("PS2", "Sony - PlayStation 2", "ps2"),
    ("MD", "Sega - Mega Drive - Genesis", "megadrive"),
    ("SMS", "Sega - Master System - Mark III", "mastersystem"),
    ("GG", "Sega - Game Gear", "gamegear"),
    ("DC", "Sega - Dreamcast", "dreamcast"),
    ("PCE", "NEC - PC Engine - TurboGrafx 16", "pcengine"),
];

/// Extensiones de ROM que se analizan.
pub const EXTENSIONS: [&str; 23] = [
    ".gba", ".gb", ".gbc", ".nes", ".sfc", ".smc", ".n64", ".z64", ".v64", ".nds", ".iso", ".chd",
    ".cue", ".m3u", ".pbp", ".cso", ".md", ".gen", ".sms", ".gg", ".pce", ".zip", ".7z",
];

/// Extensiones de imagen que cuentan como carátula existente.
pub const IMAGE_EXTENSIONS: [&str; 6] = [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"];

/// `image_extension()`: solo PNG o JPEG.
pub fn image_extension(data: &[u8]) -> Result<&'static str, String> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(".png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Ok(".jpg")
    } else {
        Err("Solo se admiten imágenes PNG o JPEG".into())
    }
}

/// `atomic_write()`: escribe en un temporal de la misma carpeta y lo sustituye.
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Ruta sin carpeta")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut n = 0u32;
    let temp = loop {
        let candidate = parent.join(format!(".romkit-{:08x}-{n}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                use std::io::Write;
                let written = file.write_all(data).and_then(|_| file.sync_all());
                drop(file);
                if let Err(e) = written {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(e.to_string());
                }
                break candidate;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e.to_string()),
        }
    };
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

/// `Path.suffix.lower() in IMAGE_EXTENSIONS`
pub fn is_image_name(name: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&pypath::suffix(name).to_lowercase().as_str())
}

/// Destino de exportación de un sistema (`Export` de Base).
#[derive(Clone, Debug)]
pub struct Export {
    pub frontend: String,
    pub root: PathBuf,
    pub roms: PathBuf,
    pub tag: String,
    pub system: String,
}

impl Export {
    pub fn new(frontend: &str, root: &Path, roms: &Path, tag: &str, system: &str) -> Self {
        Export {
            frontend: frontend.into(),
            root: root.into(),
            roms: roms.into(),
            tag: tag.into(),
            system: system.into(),
        }
    }

    /// Carpeta de las imágenes.
    pub fn directory(&self) -> PathBuf {
        match self.frontend.as_str() {
            "Cannoli" => self.root.join("Art").join(&self.tag),
            "ES-DE" => self
                .root
                .join("downloaded_media")
                .join(&self.system)
                .join("covers"),
            _ => self.root.join(&self.system).join("images"),
        }
    }

    /// `gamelist.xml` del sistema (Cannoli no tiene).
    pub fn xml_path(&self) -> Option<PathBuf> {
        match self.frontend.as_str() {
            "Cannoli" => None,
            "ES-DE" => Some(
                self.root
                    .join("gamelists")
                    .join(&self.system)
                    .join("gamelist.xml"),
            ),
            _ => Some(self.root.join(&self.system).join("gamelist.xml")),
        }
    }

    /// Imagen ya guardada con el mismo nombre que la ROM (en el orden del sistema de archivos).
    pub fn existing(&self, rom: &Path) -> Result<Option<PathBuf>, String> {
        let directory = self.directory();
        if !directory.exists() {
            return Ok(None);
        }
        let rom_stem = pypath::stem(&pypath::file_name(rom)).to_owned();
        for entry in std::fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let name = pypath::file_name(&path);
            if path.is_file() && pypath::stem(&name) == rom_stem && is_image_name(&name) {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// `save()`: guarda la imagen (si no existe), actualiza el listado y la procedencia.
    pub fn save(&self, rom: &Path, candidate: &Candidate, data: &[u8]) -> Result<PathBuf, String> {
        let xml = self.xml_path();
        let mut tree = match &xml {
            Some(path) if path.exists() => xml::parse_file(path)?,
            _ => Element::new("gameList"),
        };
        if tree.tag != "gameList" {
            return Err("El XML existente no es un gameList".into());
        }
        let extension = image_extension(data)?;
        let mut existing = self.existing(rom)?;
        let rom_name = pypath::file_name(rom);
        let fresh = self
            .directory()
            .join(format!("{}{extension}", pypath::stem(&rom_name)));
        // Más estricto que Base: nunca sustituye un archivo con el mismo nombre
        // (en Windows, «game.png» y «Game.png» son el mismo archivo).
        if existing.is_none() && fresh.exists() {
            existing = Some(fresh.clone());
        }
        let destination = existing.clone().unwrap_or(fresh);
        if existing.is_none() {
            atomic_write(&destination, data)?;
        }
        if let Some(xml) = &xml {
            let relative = rom.strip_prefix(&self.roms).map_err(|_| {
                format!(
                    "'{}' is not in the subpath of '{}'",
                    pypath::display(rom),
                    pypath::display(&self.roms)
                )
            })?;
            let relative = format!("./{}", pypath::posix(relative));
            let accepted = [
                relative.clone(),
                relative[2..].to_owned(),
                pypath::display(rom),
                pypath::posix(rom),
            ];
            let found = tree.children.iter().position(|g| {
                g.tag == "game"
                    && g.findtext("path")
                        .is_some_and(|p| accepted.iter().any(|a| a == p))
            });
            let index = match found {
                Some(i) => i,
                None => {
                    let game = tree.sub_element("game");
                    game.sub_element("path").text = Some(relative.clone());
                    game.sub_element("name").text = Some(candidate.name.clone());
                    tree.children.len() - 1
                }
            };
            if self.frontend != "ES-DE" {
                let game = &mut tree.children[index];
                let image = match game.children.iter().position(|c| c.tag == "image") {
                    Some(i) => &mut game.children[i],
                    None => game.sub_element("image"),
                };
                image.text = Some(format!("./images/{}", pypath::file_name(&destination)));
            }
            let backup = backup_path(xml);
            if xml.exists() && !backup.exists() {
                std::fs::copy(xml, &backup).map_err(|e| e.to_string())?;
            }
            xml::indent(&mut tree);
            atomic_write(xml, &xml::tostring(&tree))?;
        }
        if existing.is_none() {
            let provenance =
                PathBuf::from(format!("{}.source.json", destination.to_string_lossy()));
            atomic_write(&provenance, provenance_json(candidate)?.as_bytes())?;
        }
        Ok(destination)
    }
}

/// `xml.with_suffix(".xml.bak")`
pub fn backup_path(xml: &Path) -> PathBuf {
    let name = pypath::file_name(xml);
    xml.with_file_name(format!("{}.xml.bak", pypath::stem(&name)))
}

/// `json.dumps({**candidate.__dict__, "url": public_url(url)}, ensure_ascii=False, indent=2)`
pub fn provenance_json(candidate: &Candidate) -> Result<String, String> {
    Ok(dumps_indent(&romkit_core::ordered! {
        "name" => Ordered::Str(candidate.name.clone()),
        "url" => Ordered::Str(public_url(&candidate.url)?),
        "source" => Ordered::Str(candidate.source.clone()),
        "page" => Ordered::Str(candidate.page.clone()),
        "license" => Ordered::Str(candidate.license.clone()),
        "score" => candidate.score.map_or(Ordered::Null, Ordered::Float),
    }))
}
