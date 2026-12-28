use std::collections::BTreeMap;

use sast_source::TextSpan;

use crate::quoting;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacroVarEntry {
    pub value: String,
    pub quoted_value: Option<String>,
    pub def_site: Option<TextSpan>,
}

impl MacroVarEntry {
    fn new(value: String, def_site: Option<TextSpan>) -> Self {
        let quoted_value = quoting::has_masks(&value).then(|| value.clone());
        let value = quoting::unmask(&value);
        Self {
            value,
            quoted_value,
            def_site,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacroParam {
    pub name: String,
    pub normalized_name: String,
    pub default_value: Option<String>,
    pub is_keyword: bool,
    pub span: TextSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacroDef {
    pub name: String,
    pub normalized_name: String,
    pub params: Vec<MacroParam>,
    pub options: Vec<String>,
    pub body: String,
    pub body_span: TextSpan,
    pub header_span: TextSpan,
    pub name_span: TextSpan,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ScopeError {
    LocalOutsideMacro,
    GlobalConflictsWithLocal,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MacroTable {
    globals: BTreeMap<String, MacroVarEntry>,
    locals: Vec<BTreeMap<String, MacroVarEntry>>,
    auto_vars: BTreeMap<String, MacroVarEntry>,
    macros: BTreeMap<String, MacroDef>,
    scoped_vars: BTreeMap<String, BTreeMap<String, MacroVarEntry>>,
}

impl MacroTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_key(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    pub fn set_global(&mut self, name: &str, value: impl Into<String>, def_site: Option<TextSpan>) {
        self.globals.insert(
            Self::normalize_key(name),
            MacroVarEntry::new(value.into(), def_site),
        );
    }

    pub fn set_scoped_var(
        &mut self,
        macro_name: &str,
        name: &str,
        value: impl Into<String>,
        def_site: Option<TextSpan>,
    ) {
        let macro_key = Self::normalize_key(macro_name.trim_start_matches('%'));
        self.scoped_vars.entry(macro_key).or_default().insert(
            Self::normalize_key(name),
            MacroVarEntry::new(value.into(), def_site),
        );
    }

    pub fn scoped_vars(&self) -> &BTreeMap<String, BTreeMap<String, MacroVarEntry>> {
        &self.scoped_vars
    }

    pub fn scoped_vars_for(&self, macro_name: &str) -> Option<&BTreeMap<String, MacroVarEntry>> {
        self.scoped_vars
            .get(Self::normalize_key(macro_name.trim_start_matches('%')).as_str())
    }

    pub fn set_auto(&mut self, name: &str, value: impl Into<String>) {
        self.auto_vars.insert(
            Self::normalize_key(name),
            MacroVarEntry::new(value.into(), None),
        );
    }

    pub fn get(&self, name: &str) -> Option<&MacroVarEntry> {
        let key = Self::normalize_key(name);
        self.locals
            .iter()
            .rev()
            .find_map(|scope| scope.get(&key))
            .or_else(|| self.globals.get(&key))
            .or_else(|| self.auto_vars.get(&key))
    }

    pub fn get_value(&self, name: &str) -> Option<&str> {
        self.get(name).map(|entry| entry.value.as_str())
    }

    pub(crate) fn get_quoted(&self, name: &str) -> Option<&str> {
        self.get(name)
            .map(|entry| entry.quoted_value.as_deref().unwrap_or(&entry.value))
    }

    pub fn push_local_scope(&mut self) {
        self.locals.push(BTreeMap::new());
    }

    pub fn pop_local_scope(&mut self) {
        self.locals.pop();
    }

    pub fn local_depth(&self) -> usize {
        self.locals.len()
    }

    pub fn set_local(
        &mut self,
        name: &str,
        value: impl Into<String>,
        def_site: Option<TextSpan>,
    ) -> Result<(), ScopeError> {
        let Some(scope) = self.locals.last_mut() else {
            return Err(ScopeError::LocalOutsideMacro);
        };
        scope.insert(
            Self::normalize_key(name),
            MacroVarEntry::new(value.into(), def_site),
        );
        Ok(())
    }

    pub fn declare_local(
        &mut self,
        name: &str,
        def_site: Option<TextSpan>,
    ) -> Result<(), ScopeError> {
        let Some(scope) = self.locals.last_mut() else {
            return Err(ScopeError::LocalOutsideMacro);
        };
        scope
            .entry(Self::normalize_key(name))
            .or_insert_with(|| MacroVarEntry::new(String::new(), def_site));
        Ok(())
    }

    pub fn declare_global(
        &mut self,
        name: &str,
        def_site: Option<TextSpan>,
    ) -> Result<(), ScopeError> {
        let key = Self::normalize_key(name);
        if self
            .locals
            .iter()
            .any(|scope| scope.contains_key(key.as_str()))
        {
            return Err(ScopeError::GlobalConflictsWithLocal);
        }
        self.globals
            .entry(key)
            .or_insert_with(|| MacroVarEntry::new(String::new(), def_site));
        Ok(())
    }

    pub fn set_let(&mut self, name: &str, value: impl Into<String>, def_site: Option<TextSpan>) {
        self.assign(name, value.into(), def_site);
    }

    /// Returns true if scope resolution selected the global table.
    pub(crate) fn assign(&mut self, name: &str, value: String, def_site: Option<TextSpan>) -> bool {
        let key = Self::normalize_key(name);
        let entry = MacroVarEntry::new(value, def_site);
        for scope in self.locals.iter_mut().rev() {
            if scope.contains_key(key.as_str()) {
                scope.insert(key, entry);
                return false;
            }
        }
        if let Some(scope) = self.locals.last_mut()
            && !self.globals.contains_key(key.as_str())
        {
            scope.insert(key, entry);
            return false;
        }
        self.globals.insert(key, entry);
        true
    }

    pub fn define_macro(&mut self, def: MacroDef) {
        self.macros.insert(def.normalized_name.clone(), def);
    }

    pub fn get_macro(&self, name: &str) -> Option<&MacroDef> {
        self.macros.get(Self::normalize_key(name).as_str())
    }

    pub fn remove_macro(&mut self, name: &str) -> Option<MacroDef> {
        self.macros.remove(Self::normalize_key(name).as_str())
    }

    pub fn globals(&self) -> &BTreeMap<String, MacroVarEntry> {
        &self.globals
    }

    pub fn auto_vars(&self) -> &BTreeMap<String, MacroVarEntry> {
        &self.auto_vars
    }

    pub fn macros(&self) -> &BTreeMap<String, MacroDef> {
        &self.macros
    }
}
