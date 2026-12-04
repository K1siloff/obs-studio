//! Propriétés des sources, filtres, sorties et encodeurs (`obs-properties.c`).
//!
//! Une liste de propriétés décrit les réglages qu'un objet expose à
//! l'interface : cases à cocher, nombres, listes, chemins, couleurs,
//! groupes… Le comportement est celui de libobs :
//!
//! - l'ordre d'ajout est conservé ;
//! - un nom ne peut exister qu'une fois dans tout l'arbre (groupes compris) ;
//! - [`Properties::get`] cherche d'abord au même niveau, puis dans chaque
//!   groupe, dans l'ordre ;
//! - [`Properties::apply_settings`] appelle les rappels « modifié » du
//!   dernier au premier, le contenu d'un groupe avant le groupe lui-même ;
//! - un ajout d'élément de liste d'un autre format que la liste est ignoré.
//!
//! Différences voulues :
//! - pas de pointeur `parent` : une propriété se modifie à partir de la
//!   liste du haut ([`Properties::group_mut`] pour ajouter dans un groupe
//!   déjà attaché, avec la même vérification d'unicité qu'en C) ;
//! - les rappels sont des fermetures partagées (`Arc`) : un rappel peut
//!   retirer sa propre propriété sans lire de la mémoire libérée (le C
//!   garde des pointeurs vers les propriétés pendant `apply_settings`) ;
//! - insérer un élément au-delà de la fin d'une liste est ignoré (le C
//!   déborde du tableau) ;
//! - pas de fuite : le C perd l'ancienne URL d'un bouton quand on la
//!   remplace, et le filtre d'un chemin « enregistrer sous » à la
//!   destruction.

mod types;

pub use types::*;

use compact_str::CompactString;
use indexmap::IndexMap;
use obs_data::Data;
use obs_util::math::FramesPerSecond;
use smallvec::SmallVec;
use std::any::Any;
use std::fmt;
use std::sync::Arc;

type Hasher = foldhash::fast::RandomState;

/// Rappels relevés par `apply_settings` (sans allocation jusqu'à 8).
type Callbacks = SmallVec<[(CompactString, ModifiedFn); 8]>;

/// `OBS_PROPERTIES_DEFER_UPDATE`
pub const DEFER_UPDATE: u32 = 1 << 0;

/// Rappel « modifié » : reçoit la liste du haut, le nom de la propriété et
/// les réglages ; renvoie vrai si l'interface doit se redessiner.
pub type ModifiedFn = Arc<dyn Fn(&mut Properties, &str, &mut Data) -> bool + Send + Sync>;

/// Rappel d'un bouton : reçoit la liste du haut et le nom du bouton.
pub type ClickedFn = Arc<dyn Fn(&mut Properties, &str) -> bool + Send + Sync>;

// ------------------------------------------------------------ données

#[derive(Clone, Debug, PartialEq)]
pub struct IntData {
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub number_type: NumberType,
    pub suffix: Option<CompactString>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FloatData {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub number_type: NumberType,
    pub suffix: Option<CompactString>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextData {
    pub text_type: TextType,
    pub monospace: bool,
    pub info_type: TextInfoType,
    pub info_word_wrap: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathData {
    pub path_type: PathType,
    /// Filtre de fichiers (seulement pour `File` et `FileSave`).
    pub filter: Option<CompactString>,
    pub default_path: Option<CompactString>,
}

/// Valeur d'un élément de liste.
#[derive(Clone, Debug, PartialEq)]
pub enum ListValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(Option<CompactString>),
}

impl ListValue {
    fn format(&self) -> ComboFormat {
        match self {
            ListValue::Int(_) => ComboFormat::Int,
            ListValue::Float(_) => ComboFormat::Float,
            ListValue::Bool(_) => ComboFormat::Bool,
            ListValue::String(_) => ComboFormat::String,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub name: Option<CompactString>,
    pub disabled: bool,
    pub value: ListValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListData {
    pub combo_type: ComboType,
    pub format: ComboFormat,
    pub items: Vec<ListItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditableListData {
    pub list_type: EditableListType,
    pub filter: Option<CompactString>,
    pub default_path: Option<CompactString>,
}

#[derive(Clone)]
pub struct ButtonData {
    pub button_type: ButtonType,
    pub url: Option<CompactString>,
    pub clicked: Option<ClickedFn>,
}

impl fmt::Debug for ButtonData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ButtonData")
            .field("button_type", &self.button_type)
            .field("url", &self.url)
            .field("clicked", &self.clicked.is_some())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameRateOption {
    pub name: Option<CompactString>,
    pub description: Option<CompactString>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameRateData {
    pub options: Vec<FrameRateOption>,
    /// Plages `(min, max)`.
    pub ranges: Vec<(FramesPerSecond, FramesPerSecond)>,
}

#[derive(Clone, Debug)]
pub struct GroupData {
    pub group_type: GroupType,
    pub content: Properties,
}

/// Données propres au type de la propriété.
#[derive(Clone, Debug)]
pub enum PropertyKind {
    Bool,
    Int(IntData),
    Float(FloatData),
    Text(TextData),
    Path(PathData),
    List(ListData),
    Color,
    Button(ButtonData),
    Font,
    EditableList(EditableListData),
    FrameRate(FrameRateData),
    Group(GroupData),
    ColorAlpha,
}

impl PropertyKind {
    pub fn property_type(&self) -> PropertyType {
        match self {
            PropertyKind::Bool => PropertyType::Bool,
            PropertyKind::Int(_) => PropertyType::Int,
            PropertyKind::Float(_) => PropertyType::Float,
            PropertyKind::Text(_) => PropertyType::Text,
            PropertyKind::Path(_) => PropertyType::Path,
            PropertyKind::List(_) => PropertyType::List,
            PropertyKind::Color => PropertyType::Color,
            PropertyKind::Button(_) => PropertyType::Button,
            PropertyKind::Font => PropertyType::Font,
            PropertyKind::EditableList(_) => PropertyType::EditableList,
            PropertyKind::FrameRate(_) => PropertyType::FrameRate,
            PropertyKind::Group(_) => PropertyType::Group,
            PropertyKind::ColorAlpha => PropertyType::ColorAlpha,
        }
    }
}

// ----------------------------------------------------------- propriété

#[derive(Clone)]
pub struct Property {
    name: CompactString,
    description: Option<CompactString>,
    long_description: Option<CompactString>,
    visible: bool,
    enabled: bool,
    kind: PropertyKind,
    modified: Option<ModifiedFn>,
}

impl fmt::Debug for Property {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Property")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("visible", &self.visible)
            .field("enabled", &self.enabled)
            .field("kind", &self.kind)
            .field("modified", &self.modified.is_some())
            .finish_non_exhaustive()
    }
}

fn opt(s: Option<&str>) -> Option<CompactString> {
    s.map(CompactString::from)
}

impl Property {
    /// `new_prop` : visible et active.
    pub fn new(name: &str, description: Option<&str>, kind: PropertyKind) -> Self {
        Self {
            name: CompactString::from(name),
            description: opt(description),
            long_description: None,
            visible: true,
            enabled: true,
            kind,
            modified: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
    pub fn long_description(&self) -> Option<&str> {
        self.long_description.as_deref()
    }
    pub fn property_type(&self) -> PropertyType {
        self.kind.property_type()
    }
    pub fn kind(&self) -> &PropertyKind {
        &self.kind
    }
    pub fn kind_mut(&mut self) -> &mut PropertyKind {
        &mut self.kind
    }
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn has_modified_callback(&self) -> bool {
        self.modified.is_some()
    }

    pub fn set_visible(&mut self, v: bool) -> &mut Self {
        self.visible = v;
        self
    }
    pub fn set_enabled(&mut self, v: bool) -> &mut Self {
        self.enabled = v;
        self
    }
    /// `obs_property_set_description` : une chaîne vide efface.
    pub fn set_description(&mut self, d: Option<&str>) -> &mut Self {
        self.description = d.filter(|d| !d.is_empty()).map(CompactString::from);
        self
    }
    pub fn set_long_description(&mut self, d: Option<&str>) -> &mut Self {
        self.long_description = d.filter(|d| !d.is_empty()).map(CompactString::from);
        self
    }

    /// `obs_property_set_modified_callback`
    pub fn set_modified_callback(
        &mut self,
        f: impl Fn(&mut Properties, &str, &mut Data) -> bool + Send + Sync + 'static,
    ) -> &mut Self {
        self.modified = Some(Arc::new(f));
        self
    }

    // ---- nombres

    pub fn int(&self) -> Option<&IntData> {
        match &self.kind {
            PropertyKind::Int(d) => Some(d),
            _ => None,
        }
    }
    pub fn float(&self) -> Option<&FloatData> {
        match &self.kind {
            PropertyKind::Float(d) => Some(d),
            _ => None,
        }
    }
    /// `obs_property_int_set_limits` (sans effet sur un autre type).
    pub fn int_set_limits(&mut self, min: i32, max: i32, step: i32) -> &mut Self {
        if let PropertyKind::Int(d) = &mut self.kind {
            (d.min, d.max, d.step) = (min, max, step);
        }
        self
    }
    pub fn float_set_limits(&mut self, min: f64, max: f64, step: f64) -> &mut Self {
        if let PropertyKind::Float(d) = &mut self.kind {
            (d.min, d.max, d.step) = (min, max, step);
        }
        self
    }
    pub fn int_set_suffix(&mut self, suffix: Option<&str>) -> &mut Self {
        if let PropertyKind::Int(d) = &mut self.kind {
            d.suffix = opt(suffix);
        }
        self
    }
    pub fn float_set_suffix(&mut self, suffix: Option<&str>) -> &mut Self {
        if let PropertyKind::Float(d) = &mut self.kind {
            d.suffix = opt(suffix);
        }
        self
    }

    // ---- texte

    pub fn text(&self) -> Option<&TextData> {
        match &self.kind {
            PropertyKind::Text(d) => Some(d),
            _ => None,
        }
    }
    pub fn text_set_monospace(&mut self, v: bool) -> &mut Self {
        if let PropertyKind::Text(d) = &mut self.kind {
            d.monospace = v;
        }
        self
    }
    pub fn text_set_info_type(&mut self, t: TextInfoType) -> &mut Self {
        if let PropertyKind::Text(d) = &mut self.kind {
            d.info_type = t;
        }
        self
    }
    pub fn text_set_info_word_wrap(&mut self, v: bool) -> &mut Self {
        if let PropertyKind::Text(d) = &mut self.kind {
            d.info_word_wrap = v;
        }
        self
    }

    pub fn path(&self) -> Option<&PathData> {
        match &self.kind {
            PropertyKind::Path(d) => Some(d),
            _ => None,
        }
    }

    pub fn editable_list(&self) -> Option<&EditableListData> {
        match &self.kind {
            PropertyKind::EditableList(d) => Some(d),
            _ => None,
        }
    }

    // ---- boutons

    pub fn button(&self) -> Option<&ButtonData> {
        match &self.kind {
            PropertyKind::Button(d) => Some(d),
            _ => None,
        }
    }
    pub fn button_set_type(&mut self, t: ButtonType) -> &mut Self {
        if let PropertyKind::Button(d) = &mut self.kind {
            d.button_type = t;
        }
        self
    }
    pub fn button_set_url(&mut self, url: Option<&str>) -> &mut Self {
        if let PropertyKind::Button(d) = &mut self.kind {
            d.url = opt(url);
        }
        self
    }

    // ---- listes

    pub fn list(&self) -> Option<&ListData> {
        match &self.kind {
            PropertyKind::List(d) => Some(d),
            _ => None,
        }
    }

    fn list_mut(&mut self) -> Option<&mut ListData> {
        match &mut self.kind {
            PropertyKind::List(d) => Some(d),
            _ => None,
        }
    }

    /// `obs_property_list_add_*` : position de l'élément, ou `None` si la
    /// propriété n'est pas une liste de ce format (le C renvoie alors 0).
    pub fn list_add(&mut self, name: Option<&str>, value: ListValue) -> Option<usize> {
        let d = self.list_mut().filter(|d| d.format == value.format())?;
        d.items.push(ListItem { name: opt(name), disabled: false, value });
        Some(d.items.len() - 1)
    }
    pub fn list_add_string(&mut self, name: &str, value: &str) -> Option<usize> {
        self.list_add(Some(name), ListValue::String(Some(CompactString::from(value))))
    }
    pub fn list_add_int(&mut self, name: &str, value: i64) -> Option<usize> {
        self.list_add(Some(name), ListValue::Int(value))
    }
    pub fn list_add_float(&mut self, name: &str, value: f64) -> Option<usize> {
        self.list_add(Some(name), ListValue::Float(value))
    }
    pub fn list_add_bool(&mut self, name: &str, value: bool) -> Option<usize> {
        self.list_add(Some(name), ListValue::Bool(value))
    }

    /// `obs_property_list_insert_*` : vrai si inséré.
    pub fn list_insert(&mut self, idx: usize, name: Option<&str>, value: ListValue) -> bool {
        match self.list_mut().filter(|d| d.format == value.format() && idx <= d.items.len()) {
            Some(d) => {
                d.items.insert(idx, ListItem { name: opt(name), disabled: false, value });
                true
            }
            None => false,
        }
    }

    pub fn list_clear(&mut self) {
        if let Some(d) = self.list_mut() {
            d.items.clear();
        }
    }

    pub fn list_item_remove(&mut self, idx: usize) {
        if let Some(d) = self.list_mut()
            && idx < d.items.len()
        {
            d.items.remove(idx);
        }
    }

    pub fn list_item_disable(&mut self, idx: usize, disabled: bool) {
        if let Some(item) = self.list_mut().and_then(|d| d.items.get_mut(idx)) {
            item.disabled = disabled;
        }
    }

    pub fn list_item_count(&self) -> usize {
        self.list().map_or(0, |d| d.items.len())
    }

    // ---- fréquences d'images

    pub fn frame_rate(&self) -> Option<&FrameRateData> {
        match &self.kind {
            PropertyKind::FrameRate(d) => Some(d),
            _ => None,
        }
    }

    fn frame_rate_mut(&mut self) -> Option<&mut FrameRateData> {
        match &mut self.kind {
            PropertyKind::FrameRate(d) => Some(d),
            _ => None,
        }
    }

    pub fn frame_rate_clear(&mut self) {
        if let Some(d) = self.frame_rate_mut() {
            d.options.clear();
            d.ranges.clear();
        }
    }
    pub fn frame_rate_options_clear(&mut self) {
        if let Some(d) = self.frame_rate_mut() {
            d.options.clear();
        }
    }
    pub fn frame_rate_fps_ranges_clear(&mut self) {
        if let Some(d) = self.frame_rate_mut() {
            d.ranges.clear();
        }
    }
    /// `obs_property_frame_rate_option_add`
    pub fn frame_rate_option_add(&mut self, name: Option<&str>, description: Option<&str>) -> Option<usize> {
        let d = self.frame_rate_mut()?;
        d.options.push(FrameRateOption { name: opt(name), description: opt(description) });
        Some(d.options.len() - 1)
    }
    pub fn frame_rate_fps_range_add(&mut self, min: FramesPerSecond, max: FramesPerSecond) -> Option<usize> {
        let d = self.frame_rate_mut()?;
        d.ranges.push((min, max));
        Some(d.ranges.len() - 1)
    }
    pub fn frame_rate_option_insert(&mut self, idx: usize, name: Option<&str>, description: Option<&str>) {
        if let Some(d) = self.frame_rate_mut().filter(|d| idx <= d.options.len()) {
            d.options.insert(idx, FrameRateOption { name: opt(name), description: opt(description) });
        }
    }
    pub fn frame_rate_fps_range_insert(&mut self, idx: usize, min: FramesPerSecond, max: FramesPerSecond) {
        if let Some(d) = self.frame_rate_mut().filter(|d| idx <= d.ranges.len()) {
            d.ranges.insert(idx, (min, max));
        }
    }

    // ---- groupes

    pub fn group(&self) -> Option<&GroupData> {
        match &self.kind {
            PropertyKind::Group(d) => Some(d),
            _ => None,
        }
    }

    /// Contenu d'un groupe (`obs_property_group_content`).
    pub fn group_content(&self) -> Option<&Properties> {
        self.group().map(|g| &g.content)
    }
}

// -------------------------------------------------------------- liste

/// `obs_properties_t`
#[derive(Clone, Default)]
pub struct Properties {
    props: IndexMap<CompactString, Property, Hasher>,
    /// Nombre de propriétés de type groupe à ce niveau.
    groups: usize,
    flags: u32,
    param: Option<Arc<dyn Any + Send + Sync>>,
}

impl fmt::Debug for Properties {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Properties").field("flags", &self.flags).field("props", &self.props).finish_non_exhaustive()
    }
}

/// Emplacement où ajouter des propriétés : la liste elle-même ou un
/// groupe déjà attaché (voir [`Properties::group_mut`]).
pub trait PropertyContainer {
    /// Ajoute une propriété construite à la main ; `None` si le nom existe
    /// déjà quelque part dans l'arbre.
    fn add(&mut self, p: Property) -> Option<&mut Property>;

    fn add_bool(&mut self, name: &str, desc: &str) -> Option<&mut Property> {
        self.add(Property::new(name, Some(desc), PropertyKind::Bool))
    }

    fn add_int(&mut self, name: &str, desc: &str, min: i32, max: i32, step: i32) -> Option<&mut Property> {
        let d = IntData { min, max, step, number_type: NumberType::Scroller, suffix: None };
        self.add(Property::new(name, Some(desc), PropertyKind::Int(d)))
    }

    fn add_int_slider(&mut self, name: &str, desc: &str, min: i32, max: i32, step: i32) -> Option<&mut Property> {
        let d = IntData { min, max, step, number_type: NumberType::Slider, suffix: None };
        self.add(Property::new(name, Some(desc), PropertyKind::Int(d)))
    }

    fn add_float(&mut self, name: &str, desc: &str, min: f64, max: f64, step: f64) -> Option<&mut Property> {
        let d = FloatData { min, max, step, number_type: NumberType::Scroller, suffix: None };
        self.add(Property::new(name, Some(desc), PropertyKind::Float(d)))
    }

    fn add_float_slider(&mut self, name: &str, desc: &str, min: f64, max: f64, step: f64) -> Option<&mut Property> {
        let d = FloatData { min, max, step, number_type: NumberType::Slider, suffix: None };
        self.add(Property::new(name, Some(desc), PropertyKind::Float(d)))
    }

    fn add_text(&mut self, name: &str, desc: &str, text_type: TextType) -> Option<&mut Property> {
        let d = TextData { text_type, monospace: false, info_type: TextInfoType::Normal, info_word_wrap: true };
        self.add(Property::new(name, Some(desc), PropertyKind::Text(d)))
    }

    fn add_path(
        &mut self,
        name: &str,
        desc: &str,
        path_type: PathType,
        filter: Option<&str>,
        default_path: Option<&str>,
    ) -> Option<&mut Property> {
        let filter = if matches!(path_type, PathType::File | PathType::FileSave) { opt(filter) } else { None };
        let d = PathData { path_type, filter, default_path: opt(default_path) };
        self.add(Property::new(name, Some(desc), PropertyKind::Path(d)))
    }

    /// `obs_properties_add_list` : une liste modifiable doit être de
    /// format texte, sinon `None`.
    fn add_list(
        &mut self,
        name: &str,
        desc: &str,
        combo_type: ComboType,
        format: ComboFormat,
    ) -> Option<&mut Property> {
        if combo_type == ComboType::Editable && format != ComboFormat::String {
            log::warn!("List '{name}', error: Editable combo boxes must be of the 'string' type");
            return None;
        }
        let d = ListData { combo_type, format, items: Vec::new() };
        self.add(Property::new(name, Some(desc), PropertyKind::List(d)))
    }

    fn add_color(&mut self, name: &str, desc: &str) -> Option<&mut Property> {
        self.add(Property::new(name, Some(desc), PropertyKind::Color))
    }

    fn add_color_alpha(&mut self, name: &str, desc: &str) -> Option<&mut Property> {
        self.add(Property::new(name, Some(desc), PropertyKind::ColorAlpha))
    }

    /// `obs_properties_add_button2`
    fn add_button(
        &mut self,
        name: &str,
        text: &str,
        clicked: impl Fn(&mut Properties, &str) -> bool + Send + Sync + 'static,
    ) -> Option<&mut Property>
    where
        Self: Sized,
    {
        let d = ButtonData { button_type: ButtonType::Default, url: None, clicked: Some(Arc::new(clicked)) };
        self.add(Property::new(name, Some(text), PropertyKind::Button(d)))
    }

    fn add_font(&mut self, name: &str, desc: &str) -> Option<&mut Property> {
        self.add(Property::new(name, Some(desc), PropertyKind::Font))
    }

    fn add_editable_list(
        &mut self,
        name: &str,
        desc: &str,
        list_type: EditableListType,
        filter: Option<&str>,
        default_path: Option<&str>,
    ) -> Option<&mut Property> {
        let d = EditableListData { list_type, filter: opt(filter), default_path: opt(default_path) };
        self.add(Property::new(name, Some(desc), PropertyKind::EditableList(d)))
    }

    fn add_frame_rate(&mut self, name: &str, desc: &str) -> Option<&mut Property> {
        self.add(Property::new(name, Some(desc), PropertyKind::FrameRate(FrameRateData::default())))
    }

    /// `obs_properties_add_group` : `None` si le nom du groupe ou l'un des
    /// noms de premier niveau de son contenu existe déjà (comme en C, les
    /// sous-groupes du contenu ne sont pas vérifiés).
    fn add_group(
        &mut self,
        name: &str,
        desc: &str,
        group_type: GroupType,
        content: Properties,
    ) -> Option<&mut Property>;
}

impl Properties {
    pub fn new() -> Self {
        Self::default()
    }

    /// `obs_properties_create_param`
    pub fn with_param(param: Arc<dyn Any + Send + Sync>) -> Self {
        Self { param: Some(param), ..Self::default() }
    }

    pub fn flags(&self) -> u32 {
        self.flags
    }
    pub fn set_flags(&mut self, flags: u32) {
        self.flags = flags;
    }
    pub fn param(&self) -> Option<&Arc<dyn Any + Send + Sync>> {
        self.param.as_ref()
    }
    pub fn set_param(&mut self, param: Option<Arc<dyn Any + Send + Sync>>) {
        self.param = param;
    }

    pub fn len(&self) -> usize {
        self.props.len()
    }
    pub fn is_empty(&self) -> bool {
        self.props.is_empty()
    }

    /// Propriétés de ce niveau, dans l'ordre (`obs_properties_first` puis
    /// `obs_property_next`).
    pub fn iter(&self) -> impl Iterator<Item = &Property> {
        self.props.values()
    }

    /// `contains_prop` : ce niveau puis les groupes.
    pub fn contains(&self, name: &str) -> bool {
        if self.props.contains_key(name) {
            return true;
        }
        self.groups > 0 && self.props.values().filter_map(Property::group_content).any(|g| g.contains(name))
    }

    /// `obs_properties_get` : ce niveau d'abord, puis chaque groupe.
    pub fn get(&self, name: &str) -> Option<&Property> {
        if let Some(p) = self.props.get(name) {
            return Some(p);
        }
        if self.groups == 0 {
            return None;
        }
        self.props.values().filter_map(Property::group_content).find_map(|g| g.get(name))
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Property> {
        if self.props.contains_key(name) {
            return self.props.get_mut(name);
        }
        if self.groups == 0 {
            return None;
        }
        self.props.values_mut().find_map(|p| match &mut p.kind {
            PropertyKind::Group(g) => g.content.get_mut(name),
            _ => None,
        })
    }

    /// Chemin des groupes menant à `name` (vide s'il est à ce niveau).
    fn path_to(&self, name: &str) -> Option<Vec<String>> {
        if self.props.contains_key(name) {
            return Some(Vec::new());
        }
        if self.groups == 0 {
            return None;
        }
        self.props.values().find_map(|p| {
            let mut path = p.group_content()?.path_to(name)?;
            path.insert(0, p.name.to_string());
            Some(path)
        })
    }

    fn content_at_mut(&mut self, path: &[String]) -> Option<&mut Properties> {
        let mut cur = self;
        for g in path {
            cur = match &mut cur.props.get_mut(g.as_str())?.kind {
                PropertyKind::Group(d) => &mut d.content,
                _ => return None,
            };
        }
        Some(cur)
    }

    /// Accès à un groupe déjà attaché pour y ajouter des propriétés, avec
    /// la vérification d'unicité sur tout l'arbre (le C passe par le
    /// pointeur `parent` du groupe).
    pub fn group_mut(&mut self, group: &str) -> Option<GroupMut<'_>> {
        let mut path = self.path_to(group)?;
        self.get(group)?.group()?;
        path.push(group.to_owned());
        Some(GroupMut { top: self, path })
    }

    /// `obs_properties_remove_by_name` : à ce niveau s'il y est, sinon
    /// dans chaque groupe.
    pub fn remove(&mut self, name: &str) {
        if let Some(p) = self.props.shift_remove(name) {
            if p.property_type() == PropertyType::Group {
                self.groups -= 1;
            }
            return;
        }
        if self.groups == 0 {
            return;
        }
        for p in self.props.values_mut() {
            if let PropertyKind::Group(g) = &mut p.kind {
                g.content.remove(name);
            }
        }
    }

    fn insert(&mut self, p: Property) -> &mut Property {
        if p.property_type() == PropertyType::Group {
            self.groups += 1;
        }
        let (idx, _) = self.props.insert_full(p.name.clone(), p);
        &mut self.props[idx]
    }

    fn check_group(&self, name: &str, content: &Properties) -> bool {
        if self.contains(name) {
            log::warn!("Property '{name}' exists");
            return false;
        }
        content.props.keys().all(|k| !self.contains(k))
    }

    /// Ordre des rappels de `apply_settings` (`obs_properties_apply_settings_internal`).
    fn collect_callbacks(&self, out: &mut Callbacks) {
        for p in self.props.values() {
            if let Some(g) = p.group_content() {
                g.collect_callbacks(out);
            }
            if let Some(f) = &p.modified {
                out.push((p.name.clone(), f.clone()));
            }
        }
    }

    /// `obs_properties_apply_settings` : appelle chaque rappel « modifié »,
    /// du dernier au premier.
    pub fn apply_settings(&mut self, settings: &mut Data) {
        let mut callbacks = Callbacks::new();
        self.collect_callbacks(&mut callbacks);
        for (name, f) in callbacks.into_iter().rev() {
            f(self, &name, settings);
        }
    }

    /// `obs_property_modified` : vrai si l'interface doit se redessiner.
    pub fn property_modified(&mut self, name: &str, settings: &mut Data) -> bool {
        match self.get(name).and_then(|p| p.modified.clone()) {
            Some(f) => f(self, name, settings),
            None => false,
        }
    }

    /// `obs_property_button_clicked`
    pub fn button_clicked(&mut self, name: &str) -> bool {
        match self.get(name).and_then(Property::button).and_then(|b| b.clicked.clone()) {
            Some(f) => f(self, name),
            None => false,
        }
    }
}

impl PropertyContainer for Properties {
    fn add(&mut self, p: Property) -> Option<&mut Property> {
        if self.contains(&p.name) {
            log::warn!("Property '{}' exists", p.name);
            return None;
        }
        Some(self.insert(p))
    }

    fn add_group(
        &mut self,
        name: &str,
        desc: &str,
        group_type: GroupType,
        content: Properties,
    ) -> Option<&mut Property> {
        if !self.check_group(name, &content) {
            return None;
        }
        Some(self.insert(Property::new(name, Some(desc), PropertyKind::Group(GroupData { group_type, content }))))
    }
}

/// Groupe attaché, ouvert en écriture depuis la liste du haut.
pub struct GroupMut<'a> {
    top: &'a mut Properties,
    path: Vec<String>,
}

impl GroupMut<'_> {
    pub fn content(&mut self) -> &mut Properties {
        self.top.content_at_mut(&self.path).expect("chemin de groupe valide")
    }
}

impl PropertyContainer for GroupMut<'_> {
    fn add(&mut self, p: Property) -> Option<&mut Property> {
        if self.top.contains(&p.name) {
            log::warn!("Property '{}' exists", p.name);
            return None;
        }
        Some(self.content().insert(p))
    }

    fn add_group(
        &mut self,
        name: &str,
        desc: &str,
        group_type: GroupType,
        content: Properties,
    ) -> Option<&mut Property> {
        if !self.top.check_group(name, &content) {
            return None;
        }
        let group = Property::new(name, Some(desc), PropertyKind::Group(GroupData { group_type, content }));
        Some(self.content().insert(group))
    }
}

#[cfg(test)]
mod tests;
