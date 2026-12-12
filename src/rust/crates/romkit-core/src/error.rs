//! Errores equivalentes a los de `romkit_core.errors`.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// `ValidationError`: datos que no cumplen el contrato.
    Validation,
    /// `SerializationError`: JSONL, TOML o JSON ilegibles.
    Serialization,
    /// `PlatformError`: imagen o estructura de plataforma no válida.
    Platform,
    /// `WorkspaceError`: rutas o metadatos del workspace.
    Workspace,
    /// Error de entrada/salida.
    Io,
}

impl ErrorKind {
    /// Nombre de la excepción equivalente en Base.
    pub fn python_name(self) -> &'static str {
        match self {
            ErrorKind::Validation => "ValidationError",
            ErrorKind::Serialization => "SerializationError",
            ErrorKind::Platform => "PlatformError",
            ErrorKind::Workspace => "WorkspaceError",
            ErrorKind::Io => "OSError",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
    /// Operación cancelada (al cerrar la ventana): `TaskCancelled` en Base.
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Validation, "Operación cancelada")
    }

    pub fn is_cancelled(&self) -> bool {
        self.message == "Operación cancelada"
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Validation, message)
    }
    pub fn serialization(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Serialization, message)
    }
    pub fn platform(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Platform, message)
    }
    pub fn workspace(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Workspace, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::new(ErrorKind::Io, e.to_string())
    }
}
