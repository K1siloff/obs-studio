//! Énumérations de `obs-properties.h`, avec leurs valeurs numériques C.

macro_rules! c_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident = $value:expr),+ $(,)? } default $default:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Valeur de l'énumération C.
            pub const fn to_int(self) -> i32 {
                match self {
                    $($name::$variant => $value),+
                }
            }

            /// Depuis la valeur C (`None` si inconnue).
            pub const fn from_int(v: i32) -> Option<Self> {
                match v {
                    $($value => Some($name::$variant),)+
                    _ => None,
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                $name::$default
            }
        }
    };
}

c_enum! {
    /// `enum obs_property_type`
    PropertyType {
        Invalid = 0, Bool = 1, Int = 2, Float = 3, Text = 4, Path = 5, List = 6, Color = 7,
        Button = 8, Font = 9, EditableList = 10, FrameRate = 11, Group = 12, ColorAlpha = 13,
    } default Invalid
}

c_enum! {
    /// `enum obs_combo_format`
    ComboFormat { Invalid = 0, Int = 1, Float = 2, String = 3, Bool = 4 } default Invalid
}

c_enum! {
    /// `enum obs_combo_type`
    ComboType { Invalid = 0, Editable = 1, List = 2, Radio = 3 } default Invalid
}

c_enum! {
    /// `enum obs_editable_list_type`
    EditableListType { Strings = 0, Files = 1, FilesAndUrls = 2 } default Strings
}

c_enum! {
    /// `enum obs_path_type`
    PathType { File = 0, FileSave = 1, Directory = 2 } default File
}

c_enum! {
    /// `enum obs_text_type`
    TextType { Default = 0, Password = 1, Multiline = 2, Info = 3 } default Default
}

c_enum! {
    /// `enum obs_text_info_type`
    TextInfoType { Normal = 0, Warning = 1, Error = 2 } default Normal
}

c_enum! {
    /// `enum obs_number_type`
    NumberType { Scroller = 0, Slider = 1 } default Scroller
}

c_enum! {
    /// `enum obs_group_type`
    GroupType { Invalid = 0, Normal = 1, Checkable = 2 } default Invalid
}

c_enum! {
    /// `enum obs_button_type`
    ButtonType { Default = 0, Url = 1 } default Default
}

/// Styles d'une police (`OBS_FONT_*`).
pub mod font_flags {
    pub const BOLD: u32 = 1 << 0;
    pub const ITALIC: u32 = 1 << 1;
    pub const UNDERLINE: u32 = 1 << 2;
    pub const STRIKEOUT: u32 = 1 << 3;
}
