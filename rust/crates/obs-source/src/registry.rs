//! Registre des types de sources (`obs_register_source_s`, `get_source_info`).

use crate::{SourceKind, SourceType, flags};
use std::fmt;
use std::sync::Arc;

/// Type enregistré, avec son identifiant versionné et ses drapeaux
/// définitifs (certains sont imposés à l'enregistrement).
#[derive(Clone)]
pub struct RegisteredType {
    /// Identifiant versionné (`info->id` après enregistrement), par exemple
    /// `color_source_v3` ; égal à l'identifiant si la version est nulle.
    pub versioned_id: String,
    pub output_flags: u32,
    pub info: Arc<dyn SourceType>,
}

impl RegisteredType {
    pub fn id(&self) -> &str {
        self.info.id()
    }
    pub fn kind(&self) -> SourceKind {
        self.info.kind()
    }
}

impl fmt::Debug for RegisteredType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisteredType")
            .field("versioned_id", &self.versioned_id)
            .field("kind", &self.kind())
            .field("output_flags", &self.output_flags)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// Même identifiant et même version déjà enregistrés.
    Duplicate(String),
    /// Une source composite ne peut pas être audio ni asynchrone.
    CompositeWithAudioOrAsync(String),
    /// Source vidéo synchrone sans taille, ou composite sans mixage audio.
    MissingCallback(String, &'static str),
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegisterError::Duplicate(id) => write!(f, "la source « {id} » existe déjà"),
            RegisterError::CompositeWithAudioOrAsync(id) => {
                write!(f, "« {id} » : une source composite ne peut être ni audio ni asynchrone")
            }
            RegisterError::MissingCallback(id, cb) => write!(f, "« {id} » : rappel obligatoire absent ({cb})"),
        }
    }
}

impl std::error::Error for RegisterError {}

#[derive(Default, Clone)]
pub struct Registry {
    types: Vec<RegisteredType>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.types.iter().map(|t| &t.versioned_id)).finish()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// `obs_register_source_s`
    pub fn register(&mut self, info: Arc<dyn SourceType>) -> Result<&RegisteredType, RegisterError> {
        let id = info.id().to_owned();
        if self.find_version(&id, info.version()).is_some() {
            log::warn!("Source '{id}' already exists!  Duplicate library?");
            return Err(RegisterError::Duplicate(id));
        }

        let mut out = info.output_flags();
        match info.kind() {
            // Un filtre audio seul est toujours traité comme asynchrone.
            SourceKind::Filter if out & flags::VIDEO == 0 => out |= flags::ASYNC,
            SourceKind::Transition => out |= flags::COMPOSITE | flags::VIDEO | flags::CUSTOM_DRAW,
            _ => {}
        }
        if out & flags::COMPOSITE != 0 && out & (flags::AUDIO | flags::ASYNC) != 0 {
            return Err(RegisterError::CompositeWithAudioOrAsync(id));
        }
        // Les vérifications portent sur les drapeaux d'origine, comme en C.
        let declared = info.output_flags();
        if !matches!(info.kind(), SourceKind::Filter | SourceKind::Transition)
            && declared & flags::VIDEO != 0
            && declared & flags::ASYNC == 0
            && !info.has_size()
        {
            return Err(RegisterError::MissingCallback(id, "get_width/get_height"));
        }
        if out & flags::COMPOSITE != 0 && !info.has_audio_render() {
            return Err(RegisterError::MissingCallback(id, "audio_render"));
        }

        let versioned_id = if info.version() != 0 { format!("{id}_v{}", info.version()) } else { id };
        self.types.push(RegisteredType { versioned_id, output_flags: out, info });
        Ok(self.types.last().expect("vient d'être ajouté"))
    }

    /// `get_source_info` : par identifiant versionné.
    pub fn find(&self, versioned_id: &str) -> Option<&RegisteredType> {
        self.types.iter().find(|t| t.versioned_id == versioned_id)
    }

    /// `get_source_info2` : par identifiant sans version et version.
    pub fn find_version(&self, id: &str, version: u32) -> Option<&RegisteredType> {
        self.types.iter().find(|t| t.info.id() == id && t.info.version() == version)
    }

    /// Types d'une catégorie, dans l'ordre d'enregistrement
    /// (`obs_enum_input_types`…).
    pub fn of_kind(&self, kind: SourceKind) -> impl Iterator<Item = &RegisteredType> {
        self.types.iter().filter(move |t| t.kind() == kind)
    }

    pub fn iter(&self) -> impl Iterator<Item = &RegisteredType> {
        self.types.iter()
    }
}
