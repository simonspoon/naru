//! The icons gpui-component draws (task 2977). GPUI loads an `IconName`'s SVG
//! through the application's `AssetSource`, and this crate had none, so every
//! icon (the dock tab's close ×, the tab bar's menu, the number and password
//! inputs' controls) drew an empty box. `assets/icons/` holds the lucide SVGs
//! (ISC, `assets/icons/LICENSE-LUCIDE`) of the names listed in [`ICONS`]; keep
//! the list to what the dock and the inputs in use draw.

use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($file:literal),* $(,)?) => {
        /// Every bundled icon: its path as `IconNamed::path` gives it, and its SVG.
        pub const ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $file), include_bytes!(concat!("../assets/icons/", $file)))),*
        ];
    };
}

icons!(
    // The dock: a tab's close ×, the tab bar's menu, zoom, and the
    // dock toggles of the collapsed strips.
    "close.svg",
    "ellipsis.svg",
    "maximize.svg",
    "minimize.svg",
    "panel-bottom.svg",
    "panel-bottom-open.svg",
    "panel-left.svg",
    "panel-left-open.svg",
    "panel-right.svg",
    "panel-right-open.svg",
    // Inputs: the number stepper, the password eye, a tree's chevrons.
    "minus.svg",
    "plus.svg",
    "eye.svg",
    "eye-off.svg",
    "chevron-down.svg",
    "chevron-right.svg",
);

/// Serves [`ICONS`]; install it with `Application::with_assets`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, svg)| Cow::Borrowed(*svg)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::{IconName, IconNamed};

    #[test]
    fn every_icon_the_dock_and_inputs_draw_is_bundled() {
        for name in [
            IconName::Close,
            IconName::Ellipsis,
            IconName::Maximize,
            IconName::Minimize,
            IconName::PanelBottom,
            IconName::PanelBottomOpen,
            IconName::PanelLeft,
            IconName::PanelLeftOpen,
            IconName::PanelRight,
            IconName::PanelRightOpen,
            IconName::Minus,
            IconName::Plus,
            IconName::Eye,
            IconName::EyeOff,
            IconName::ChevronDown,
            IconName::ChevronRight,
        ] {
            let path = name.path();
            let svg = Assets.load(&path).unwrap();
            assert!(
                svg.is_some_and(|s| s.starts_with(b"<svg")),
                "{path} is not bundled"
            );
        }
    }
}
