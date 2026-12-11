//! Registry of modules and tools displayed in the left module strip and
//! right tool strip. Each entry specifies an id, display name, keymap action id
//! (resolved through the active keymap), and SVG icon.

use slint::{ModelRc, VecModel};

use crate::{App, SidebarEntry, tr};

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) id: &'static str,
    pub(crate) name: fn() -> String,
    pub(crate) action: &'static str,
    pub(crate) icon: &'static [u8],
}

macro_rules! icon {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../greycard-slint/ui/icons/",
            $file
        ))
    };
}

/// Top-level workspaces in the left module strip.
pub(crate) const MODULES: &[Entry] = &[
    Entry {
        id: "library",
        // Module strip: Library workspace (grid and culling loupe)
        name: || tr!("Library"),
        action: "library",
        icon: icon!("grid-2x2.svg"),
    },
    Entry {
        id: "develop",
        // Module strip: Develop workspace
        name: || tr!("Develop"),
        action: "develop",
        icon: icon!("color-rings.svg"),
    },
];

/// Entries pinned to the bottom of the left module strip.
pub(crate) const MODULE_FOOT: &[Entry] = &[Entry {
    id: "settings",
    // Module strip: Settings sheet
    name: || tr!("Settings"),
    action: "settings",
    icon: icon!("settings.svg"),
}];

/// Develop tools in the right tool strip.
pub(crate) const DEVELOP_TOOLS: &[Entry] = &[
    Entry {
        id: "edit",
        // Tool strip: Develop adjustment sections
        name: || tr!("Edit"),
        action: "loupe",
        icon: icon!("sliders-horizontal.svg"),
    },
    Entry {
        id: "crop",
        // Tool strip: Crop, Rotate, and Perspective
        name: || tr!("Crop"),
        action: "crop",
        icon: icon!("crop.svg"),
    },
    Entry {
        id: "masks",
        // Tool strip: Local adjustment masks
        name: || tr!("Masks"),
        action: "",
        icon: icon!("circle-dashed.svg"),
    },
    Entry {
        id: "remove",
        // Tool strip: Heal, clone, and fill retouch tools
        name: || tr!("Retouch"),
        action: "remove",
        icon: icon!("eraser.svg"),
    },
];

/// Library's right tool strip: Info, which shows METADATA beside the grid.
pub(crate) const LIBRARY_TOOLS: &[Entry] = &[Entry {
    id: "info",
    // Tool strip: Info and Metadata sidebar
    name: || tr!("Info"),
    action: "info",
    icon: icon!("info.svg"),
}];

/// Cull's right tool strip: the Culling panel.
pub(crate) const CULL_TOOLS: &[Entry] = &[Entry {
    id: "cull",
    // Tool strip: Cull panel
    name: || tr!("Cull"),
    action: "",
    icon: icon!("image.svg"),
}];

/// Entries pinned to the bottom of Develop's right tool strip.
pub(crate) const DEVELOP_TOOL_FOOT: &[Entry] = LIBRARY_TOOLS;

fn model(entries: &[Entry]) -> ModelRc<SidebarEntry> {
    let mac = cfg!(target_os = "macos");
    let rows: Vec<SidebarEntry> = entries
        .iter()
        .map(|e| SidebarEntry {
            id: e.id.into(),
            name: (e.name)().into(),
            key: match crate::keys::bound_now(e.action) {
                k if k.is_empty() => Default::default(),
                k => crate::keys::platform(&k, mac).into(),
            },
            icon: slint::Image::load_from_svg_data(e.icon).unwrap_or_default(),
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// Return which Develop tools have non-default edits, in [`DEVELOP_TOOLS`] order:
/// Crop checks geometry, Masks checks adjustments, Retouch checks patches, and
/// Edit checks the remaining fields via [`greycard_library::is_default_edit`].
pub(crate) fn tool_dots(
    edit: &greycard_edit::Edit,
    path: &std::path::Path,
    iso: Option<Option<u32>>,
) -> Vec<bool> {
    let rest = || {
        let mut rest = edit.clone();
        rest.geometry = Default::default();
        rest.adjustments.clear();
        rest.retouch.patches.clear();
        !greycard_library::is_default_edit(&rest, path, iso)
    };
    DEVELOP_TOOLS
        .iter()
        .map(|t| match t.id {
            "crop" => edit.geometry != Default::default(),
            "masks" => !edit.adjustments.is_empty(),
            "remove" => !edit.retouch.patches.is_empty(),
            _ => rest(),
        })
        .collect()
}

/// Update the Develop tool strip's edited-indicator dots for the active frame.
pub(crate) fn show_tool_dots(st: &crate::State, app: &App, edit: &greycard_edit::Edit) {
    let dots = match st.current.and_then(|c| Some((c, st.path_at(c)?))) {
        Some((c, path)) => {
            let iso = st
                .file_at(c)
                .and_then(|f| st.from_row.get(f))
                .and_then(|r| r.iso);
            tool_dots(edit, path, iso)
        }
        None => Vec::new(),
    };
    use slint::Model;
    if app.get_develop_tool_dots().iter().ne(dots.iter().copied()) {
        app.set_develop_tool_dots(ModelRc::new(VecModel::from(dots)));
    }
}

/// Populate the module and tool strip models on the window in the active language.
pub(crate) fn show(app: &App) {
    app.set_module_entries(model(MODULES));
    app.set_module_foot(model(MODULE_FOOT));
    app.set_develop_tools(model(DEVELOP_TOOLS));
    app.set_develop_tool_foot(model(DEVELOP_TOOL_FOOT));
    app.set_library_tools(model(LIBRARY_TOOLS));
    app.set_cull_tools(model(CULL_TOOLS));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tools_tip_follows_its_key() {
        use slint::Model;
        let app = crate::testing::window(1);
        let crop = |app: &App| {
            app.get_develop_tools()
                .iter()
                .find(|e| e.id == "crop")
                .map(|e| e.key.to_string())
                .unwrap_or_default()
        };
        assert_eq!(crop(&app), "C");
        let moved = std::collections::BTreeMap::from([("crop".to_string(), "K".to_string())]);
        crate::keys::load(&app, &moved);
        assert_eq!(crop(&app), "K");
        crate::keys::load(&app, &Default::default());
        assert_eq!(crop(&app), "C");
    }

    #[test]
    fn the_strips_open_their_panels_and_the_lit_one_shuts() {
        let app = crate::testing::window(3);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        crate::testing::settle(&app);
        let icon = |id: &str| {
            crate::testing::keyed(&app, "StripIcon::root", id)
                .unwrap_or_else(|| panic!("the {id} icon"))
        };
        assert_eq!(app.get_tool_lit(), "edit");
        icon("crop").invoke_accessible_default_action();
        assert_eq!(app.get_panel_tab(), "Crop");
        assert_eq!(app.get_tool_lit(), "crop");
        icon("crop").invoke_accessible_default_action();
        assert!(app.get_right_hidden(), "clicking the active tool hides it");
        assert_eq!(app.get_tool_lit(), "");
        icon("masks").invoke_accessible_default_action();
        assert!(!app.get_right_hidden());
        assert_eq!(app.get_panel_tab(), "Masks");
        crate::testing::press(&app, "q");
        assert_eq!(app.get_panel_tab(), "Retouch");
        crate::testing::press(&app, "q");
        assert!(app.get_right_hidden(), "Q again hides the panel");
        // Crop hotkey (R) expands a collapsed right sidebar.
        crate::testing::press(&app, "r");
        assert!(!app.get_right_hidden(), "R expands the right sidebar");
        assert_eq!(app.get_panel_tab(), "Crop");
        // Info sits at the foot of Develop's right strip: the frame's
        // card in the panel head's place, and METADATA under it. The
        // card opens on a click.
        icon("info").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert_eq!(app.get_panel_tab(), "Info");
        assert_eq!(app.get_tool_lit(), "info");
        assert_eq!(crate::testing::count_id(&app, "App::develop-meta"), 1);
        assert_eq!(crate::testing::count_id(&app, "App::head"), 0);
        assert_eq!(crate::testing::count_id(&app, "App::develop-card"), 1);
        assert!(!app.get_info_expanded());
        let (at, size) = crate::testing::by_id(&app, "App::develop-card");
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert!(app.get_info_expanded(), "a click opens the card");
        let remove_y = icon("remove").absolute_position().y;
        let info_y = icon("info").absolute_position().y;
        assert!(
            info_y > remove_y + 100.0,
            "info sits at bottom of right strip: {info_y} vs {remove_y}"
        );
        icon("edit").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert_eq!(app.get_panel_tab(), "Develop");
        assert_eq!(crate::testing::count_id(&app, "App::head"), 1);
        // H is Retouch, as Q is; I is Info, and again puts it away.
        crate::testing::press(&app, "h");
        assert_eq!(app.get_tool_lit(), "remove");
        crate::testing::press(&app, "i");
        assert_eq!(app.get_tool_lit(), "info");
        crate::testing::press(&app, "i");
        assert!(app.get_right_hidden(), "I again hides the panel");
        crate::testing::press(&app, "i");
        assert_eq!(app.get_panel_tab(), "Info");

        // Library, by its icon: the grid, Info beside it closed at first.
        icon("library").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "library");
        assert!(app.get_grid_open());
        assert!(app.get_right_hidden(), "Info beside the grid starts closed");
        icon("info").invoke_accessible_default_action();
        crate::testing::settle(&app);
        assert!(app.get_library_right());
        assert_eq!(crate::testing::count_id(&app, "App::library-meta"), 1);
        assert_eq!(crate::testing::count_id(&app, "App::library-card"), 1);
        assert!(app.get_info_expanded(), "the card is as Develop left it");
        crate::testing::press(&app, "i");
        assert!(!app.get_library_right(), "I puts Info away");

        // Cull has a fold of its own: its panel is shown though Info
        // beside the grid is closed, under a Cull icon, and I is not its.
        crate::testing::cull_toggled(&app);
        crate::testing::settle(&app);
        assert!(app.get_cull_mode());
        assert!(!app.get_right_hidden(), "Cull's panel");
        assert_eq!(app.get_tool_lit(), "cull");
        assert!(crate::testing::keyed(&app, "StripIcon::root", "info").is_none());
        crate::testing::press(&app, "i");
        assert!(!app.get_right_hidden(), "I leaves Cull's panel");
        icon("cull").invoke_accessible_default_action();
        assert!(
            app.get_right_hidden(),
            "the lit Cull icon puts its panel away"
        );
        icon("cull").invoke_accessible_default_action();
        assert!(!app.get_right_hidden());
        // Back to the grid: Info as it was left, closed.
        crate::testing::press(&app, "g");
        crate::testing::settle(&app);
        assert!(app.get_grid_open());
        assert!(!app.get_library_right(), "the grid's Info as it was");

        // Settings and Help are action triggers, not toggle buttons.
        assert_eq!(icon("settings").accessible_checked(), Some(false));
        let help = crate::testing::keyed(&app, "StripIcon::root", "help").expect("help icon");
        assert_eq!(help.accessible_checked(), Some(false));

        // The lightbox has the whole window: no strips and no top bar,
        // and I lights nothing.
        app.invoke_lightbox_enter();
        crate::testing::settle(&app);
        assert!(app.get_right_hidden());
        assert_eq!(
            (app.get_edge_l(), app.get_edge_r(), app.get_top_h()),
            (0.0, 0.0, 0.0)
        );
        crate::testing::press(&app, "i");
        crate::testing::settle(&app);
        assert!(app.get_right_hidden());
        assert_eq!(app.get_tool_lit(), "");
        app.invoke_lightbox_leave();
        crate::testing::settle(&app);
        assert_eq!(app.get_top_h(), crate::testing::TOP_BAR);

        // Develop, by Ctrl+2. Tab puts the panes away and the strips and
        // the top bar with them; Tab again brings all back. Panes put
        // away by hand leave the strips.
        crate::testing::press_ctrl(&app, "2");
        crate::testing::settle(&app);
        assert_eq!(app.get_workspace(), "develop");
        crate::testing::press(&app, slint::platform::Key::Tab);
        assert!(app.get_chrome_away());
        assert_eq!((app.get_edge_l(), app.get_top_h()), (0.0, 0.0));
        crate::testing::press(&app, slint::platform::Key::Tab);
        assert!(!app.get_chrome_away());
        assert!(!app.get_left_hidden() && !app.get_right_hidden());
        for key in [
            slint::platform::Key::F6,
            slint::platform::Key::F7,
            slint::platform::Key::F8,
        ] {
            crate::testing::press(&app, key);
        }
        assert!(app.get_left_hidden() && app.get_right_hidden() && app.get_strip_hidden());
        assert!(!app.get_chrome_away(), "put away by hand, the strips stay");
        for key in [
            slint::platform::Key::F6,
            slint::platform::Key::F7,
            slint::platform::Key::F8,
        ] {
            crate::testing::press(&app, key);
        }

        // Frozen export-queue Develop frames ignore tool switches and light no edit tool.
        app.set_panel_tab("Develop".into());
        app.set_frozen(true);
        crate::testing::settle(&app);
        assert_eq!(app.get_tool_lit(), "");
        icon("crop").invoke_accessible_default_action();
        crate::testing::press(&app, "i");
        crate::testing::settle(&app);
        assert_eq!(app.get_panel_tab(), "Develop");
        assert_eq!(app.get_tool_lit(), "");
        app.set_frozen(false);
        crate::testing::settle(&app);
    }

    /// Each view's folds are saved apart and read back: the grid's
    /// Info, Cull's panel, and Develop's sidebars. A settings file from
    /// before they were saved apart gives each the one pair it had,
    /// except Info beside the grid, which starts closed.
    #[test]
    fn each_views_folds_are_saved_and_read_back() {
        use crate::settings::Settings;
        let app = crate::testing::window(3);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(3));
        app.invoke_select(0);
        crate::testing::settle(&app);
        // Develop: the left pane away.
        crate::testing::press(&app, slint::platform::Key::F7);
        // The grid: Info open.
        crate::testing::press_ctrl(&app, "1");
        crate::testing::settle(&app);
        crate::testing::press(&app, "i");
        // Cull: its panel away.
        crate::testing::cull_toggled(&app);
        crate::testing::settle(&app);
        crate::testing::press(&app, slint::platform::Key::F8);
        let saved = crate::panes::folds(&app);
        assert_eq!(saved["develop"], [true, false]);
        assert_eq!(saved["library"], [false, false]);
        assert_eq!(saved["cull"], [false, true]);

        // Read back into a new window, opened on Develop.
        let again = crate::testing::window(3);
        let settings = Settings {
            sidebars: saved,
            ..Settings::default()
        };
        crate::panes::show_folds(&again, &settings, false);
        assert!(
            again.get_left_hidden() && !again.get_right_hidden(),
            "Develop's"
        );
        assert_eq!(
            (
                again.get_library_left_away(),
                again.get_library_right_away()
            ),
            (false, false)
        );
        assert_eq!(
            (again.get_cull_left_away(), again.get_cull_right_away()),
            (false, true)
        );
        // `--hide-panels` puts the shown view's away for the run, and
        // saves nothing of it.
        crate::panes::show_folds(&again, &settings, true);
        assert!(again.get_left_hidden() && again.get_right_hidden());
        assert_eq!(crate::panes::folds(&again)["library"], [false, false]);

        // From an older file: the one pair, and Info closed.
        let older = Settings {
            hide_left: true,
            ..Settings::default()
        };
        let old = crate::testing::window(3);
        crate::panes::show_folds(&old, &older, false);
        let read = crate::panes::folds(&old);
        assert_eq!(read["develop"], [true, false]);
        assert_eq!(read["cull"], [true, false]);
        assert_eq!(read["library"], [true, true]);
    }

    #[test]
    fn show_loupe_stays_in_grid_when_no_folder_is_open() {
        let app = crate::testing::window(0);
        let (_state, _worker) = crate::testing::state_for(&app, Vec::new());
        app.set_grid_open(true);
        crate::testing::settle(&app);
        crate::testing::press(&app, "e");
        crate::testing::settle(&app);
        assert!(app.get_grid_open(), "no folder open: stay in the grid");
        assert_eq!(app.get_workspace(), "library");
    }

    #[test]
    fn every_entry_has_an_icon_and_a_unique_id() {
        for set in [
            MODULES,
            MODULE_FOOT,
            DEVELOP_TOOLS,
            DEVELOP_TOOL_FOOT,
            LIBRARY_TOOLS,
            CULL_TOOLS,
        ] {
            for e in set {
                assert!(
                    slint::Image::load_from_svg_data(e.icon).is_ok(),
                    "{}'s icon",
                    e.id
                );
            }
            let mut ids: Vec<&str> = set.iter().map(|e| e.id).collect();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), set.len());
        }
    }

    #[test]
    fn a_tools_dot_follows_its_part() {
        use greycard_edit::{Adjustment, Edit, retouch::Patch};
        let raw = std::path::Path::new("a.nef");
        let dots = |e: &Edit| tool_dots(e, raw, None);
        let ids: Vec<_> = DEVELOP_TOOLS.iter().map(|t| t.id).collect();
        assert_eq!(ids, ["edit", "crop", "masks", "remove"]);
        let base = Edit::default();
        assert_eq!(dots(&base), [false; 4]);
        let mut e = base.clone();
        e.light.exposure = 0.5;
        assert_eq!(dots(&e), [true, false, false, false]);
        let mut e = base.clone();
        e.geometry.angle = 2.0;
        assert_eq!(dots(&e), [false, true, false, false]);
        let mut e = base.clone();
        e.adjustments.push(Adjustment::default());
        assert_eq!(dots(&e), [false, false, true, false]);
        let mut e = base.clone();
        e.retouch.patches.push(Patch::default());
        assert_eq!(dots(&e), [false, false, false, true]);
    }
}
