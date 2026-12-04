//! Procédures appelables par leur nom (`callback/proc.c`).
//!
//! Une source ou un module expose des fonctions (« get_playlist »,
//! « restart »…) que l'interface ou les scripts appellent sans connaître
//! leur code. Comme en C, une deuxième procédure du même nom est refusée
//! et la première est gardée. La recherche passe par une table de hachage
//! au lieu d'un parcours linéaire.

use crate::calldata::Calldata;
use crate::decl::{DeclInfo, parse_decl};
use crate::signal::AddError;
use compact_str::CompactString;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

type Hasher = foldhash::fast::RandomState;
type ProcFn = dyn Fn(&mut Calldata) + Send + Sync;

struct ProcInfo {
    decl: DeclInfo,
    callback: Box<ProcFn>,
}

#[derive(Default)]
pub struct ProcHandler {
    procs: RwLock<HashMap<CompactString, Arc<ProcInfo>, Hasher>>,
}

impl fmt::Debug for ProcHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

impl ProcHandler {
    pub fn new() -> Self {
        Self::default()
    }

    /// `proc_handler_add`
    pub fn add(&self, decl: &str, proc: impl Fn(&mut Calldata) + Send + Sync + 'static) -> Result<(), AddError> {
        let info = parse_decl(decl).map_err(|e| {
            log::error!("Function declaration invalid: {decl}");
            AddError::Invalid(e)
        })?;
        let mut procs = self.procs.write().unwrap_or_else(|e| e.into_inner());
        if procs.contains_key(info.name.as_str()) {
            log::warn!("Procedure '{}' already exists", info.name);
            return Err(AddError::Exists(info.name));
        }
        procs.insert(
            CompactString::from(info.name.as_str()),
            Arc::new(ProcInfo { decl: info, callback: Box::new(proc) }),
        );
        Ok(())
    }

    /// `proc_handler_call` : faux si la procédure n'existe pas. Aucun
    /// verrou n'est tenu pendant l'appel.
    pub fn call(&self, name: &str, params: &mut Calldata) -> bool {
        let info = self.procs.read().unwrap_or_else(|e| e.into_inner()).get(name).cloned();
        match info {
            Some(info) => {
                (info.callback)(params);
                true
            }
            None => false,
        }
    }

    pub fn declaration(&self, name: &str) -> Option<DeclInfo> {
        self.procs.read().unwrap_or_else(|e| e.into_inner()).get(name).map(|p| p.decl.clone())
    }

    /// Noms des procédures, triés.
    pub fn names(&self) -> Vec<String> {
        let procs = self.procs.read().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<String> = procs.keys().map(|k| k.to_string()).collect();
        v.sort_unstable();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appel_par_nom() {
        let p = ProcHandler::new();
        p.add("int add(int a, int b)", |cd| {
            let r = cd.int("a") + cd.int("b");
            cd.set_int("return", r);
        })
        .unwrap();
        assert!(matches!(p.add("void add()", |_| {}), Err(AddError::Exists(_))));
        let mut cd = Calldata::new();
        cd.set_int("a", 2);
        cd.set_int("b", 40);
        assert!(p.call("add", &mut cd));
        assert_eq!(cd.int("return"), 42);
        assert!(!p.call("absente", &mut cd));
        assert_eq!(p.declaration("add").unwrap().to_string(), "add(1:1:a,1:1:b,1:2:return)");
    }
}
