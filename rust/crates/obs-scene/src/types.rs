//! Énumérations et petits types de `obs.h` / `obs-defs.h`.

use std::fmt;

/// Alignement (`OBS_ALIGN_*`) : combinaison de bits ; 0 = centré.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Alignment(pub u32);

impl Alignment {
    pub const CENTER: Alignment = Alignment(0);
    pub const LEFT: Alignment = Alignment(1 << 0);
    pub const RIGHT: Alignment = Alignment(1 << 1);
    pub const TOP: Alignment = Alignment(1 << 2);
    pub const BOTTOM: Alignment = Alignment(1 << 3);
    pub const TOP_LEFT: Alignment = Alignment(Self::TOP.0 | Self::LEFT.0);

    pub const fn contains(self, other: Alignment) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }

    /// Nom lisible : `haut gauche`, `centre`, `bas`…
    pub fn label(self) -> String {
        let v = if self.contains(Self::TOP) {
            "haut"
        } else if self.contains(Self::BOTTOM) {
            "bas"
        } else {
            ""
        };
        let h = if self.contains(Self::LEFT) {
            "gauche"
        } else if self.contains(Self::RIGHT) {
            "droite"
        } else {
            ""
        };
        match (v, h) {
            ("", "") => "centre".into(),
            (v, "") => v.into(),
            ("", h) => h.into(),
            (v, h) => format!("{v} {h}"),
        }
    }
}

macro_rules! int_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident = $v:expr),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $($variant = $v),+
        }

        impl $name {
            /// Valeur entière stockée dans les fichiers.
            pub const fn to_int(self) -> i64 {
                self as i64
            }

            /// Conversion depuis l'entier du fichier ; une valeur inconnue
            /// retombe sur la première variante.
            pub fn from_int(v: i64) -> Self {
                match v {
                    $(x if x == $v => Self::$variant,)+
                    _ => Self::default(),
                }
            }
        }
    };
}

int_enum!(
    /// `enum obs_bounds_type`
    BoundsType {
        None = 0,
        Stretch = 1,
        ScaleInner = 2,
        ScaleOuter = 3,
        ScaleToWidth = 4,
        ScaleToHeight = 5,
        MaxOnly = 6,
    }
);

int_enum!(
    /// `enum obs_monitoring_type`
    MonitoringType {
        None = 0,
        MonitorOnly = 1,
        MonitorAndOutput = 2,
    }
);

int_enum!(
    /// `enum obs_deinterlace_mode`
    DeinterlaceMode {
        Disable = 0,
        Discard = 1,
        Retro = 2,
        Blend = 3,
        Blend2x = 4,
        Linear = 5,
        Linear2x = 6,
        Yadif = 7,
        Yadif2x = 8,
    }
);

int_enum!(
    /// `enum obs_deinterlace_field_order`
    DeinterlaceFieldOrder {
        Top = 0,
        Bottom = 1,
    }
);

macro_rules! str_enum {
    ($(#[$m:meta])* $name:ident, default $def:ident { $($variant:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$def
            }
        }

        impl $name {
            /// Nom écrit dans les fichiers.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $s),+
                }
            }

            /// Lecture insensible à la casse (`astrcmpi`) ; inconnu → défaut.
            pub fn parse(s: &str) -> Self {
                $(if s.eq_ignore_ascii_case($s) { return Self::$variant; })+
                Self::default()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

str_enum!(
    /// `enum obs_scale_type` tel qu'écrit dans `scale_filter`.
    ScaleFilter, default Disable {
        Disable = "disable",
        Point = "point",
        Bilinear = "bilinear",
        Bicubic = "bicubic",
        Lanczos = "lanczos",
        Area = "area",
    }
);

str_enum!(
    /// `enum obs_blending_method`
    BlendMethod, default Default {
        Default = "default",
        SrgbOff = "srgb_off",
    }
);

str_enum!(
    /// `enum obs_blending_type`
    BlendType, default Normal {
        Normal = "normal",
        Additive = "additive",
        Subtract = "subtract",
        Screen = "screen",
        Multiply = "multiply",
        Lighten = "lighten",
        Darken = "darken",
    }
);

/// `struct obs_sceneitem_crop`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Crop {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Crop {
    pub const fn is_empty(&self) -> bool {
        self.left == 0 && self.top == 0 && self.right == 0 && self.bottom == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums() {
        assert_eq!(BoundsType::from_int(2), BoundsType::ScaleInner);
        assert_eq!(BoundsType::from_int(99), BoundsType::None);
        assert_eq!(ScaleFilter::parse("LANCZOS"), ScaleFilter::Lanczos);
        assert_eq!(ScaleFilter::parse("?"), ScaleFilter::Disable);
        assert_eq!(BlendType::parse("screen").as_str(), "screen");
        assert_eq!(Alignment(5).label(), "haut gauche");
        assert_eq!(Alignment::CENTER.label(), "centre");
    }
}
