//! Headless (GPUI TestPlatform) check of the Pricing tab's context-size tier
//! editor (task 2963): a built-in family's tiers are shown and editable, a tier
//! is added and removed per row (built-in, configured, and a new prefix), a
//! bad threshold is named and blocks the save, and what is saved is exactly
//! what `config::save_pricing` takes (tiers ascending; untouched ones carried).
//!
//! Alone in its binary: the config file is process-wide (`NARU_CONFIG_FILE`).

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Store, config};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn config_file(dir: &Path, initial: &Value) -> PathBuf {
    let config = dir.join("config.json");
    std::fs::write(&config, initial.to_string()).unwrap();
    // SAFETY: set before the app starts, and this binary holds one test.
    unsafe {
        std::env::set_var("NARU_CONFIG_FILE", &config);
        std::env::set_var("NARU_HOME", dir.join("home"));
        std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
        std::env::set_var("NARU_AUDIO_URL", "http://127.0.0.1:9");
    }
    config
}

fn config_json(config: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(config).unwrap_or_else(|_| b"{}".to_vec())).unwrap()
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "settings/pricing".into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1400.,
            h: 3000.,
        }),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout)
            .expect("open the main window")
    });
    Shell { window, main }
}

impl Shell {
    fn visual(&self, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), cx)
    }

    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&Shell, &mut TestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            cx.update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            if done(self, cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn find(&self, cx: &mut TestAppContext, id: &str) -> Option<Bounds<Pixels>> {
        self.visual(cx)
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
    }

    fn has(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        cx.simulate_input(self.window.into(), text);
    }

    fn saved(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the save", |s, cx| {
            s.main.read_with(cx, |m, _| {
                *m.prefs().pricing().status() == naru_desktop::prefs::Save::Saved
            })
        });
    }
}

fn thresholds(row: &Value) -> Vec<u64> {
    row["tiers"]
        .as_array()
        .map(|t| {
            t.iter()
                .map(|t| t["above_tokens"].as_u64().unwrap())
                .collect()
        })
        .unwrap_or_default()
}

#[gpui::test]
fn tiers_are_added_edited_and_removed_on_each_kind_of_row(cx: &mut TestAppContext) {
    // The built-in family that is priced by prompt length, and its one tier.
    let (prefix, built_in) = config::default_prices()
        .into_iter()
        .find(|(_, r)| !r.tiers.is_empty())
        .expect("a built-in row with tiers");
    let first = built_in.tiers[0].above_tokens;
    let tmp = tempfile::tempdir().unwrap();
    let file = config_file(
        tmp.path(),
        &json!({"pricing": {"mine": {
            "input": 1, "output": 2, "cache_read": 3, "cache_write": 4, "cache_write_1h": 5,
        }}}),
    );
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path());
    let row = format!("prefs-price-{prefix}");
    shell.wait(cx, "the table", |s, cx| {
        s.has(cx, &format!("{row}-tier0-above"))
            && s.has(cx, "prefs-price-mine-input")
            && s.main.read_with(cx, |m, _| m.prefs().pricing().loaded())
    });
    // The built-in's tier is shown, and the untouched row saves nothing.
    assert!(shell.has(cx, &format!("{row}-tiers")));
    assert!(!shell.has(cx, &format!("{row}-tier1-above")));
    assert!(!shell.has(cx, "prefs-price-mine-tier0-above"));
    assert!(
        config_json(&file)["pricing"].get(prefix).is_none(),
        "nothing is written by looking"
    );

    // Add a tier below the built-in's: it is saved first (ascending), the
    // built-in's tier rides along, and the blank rate boxes are the built-in's.
    shell.click(cx, &format!("{row}-tier-add"));
    shell.wait(cx, "the new tier", |s, cx| {
        s.has(cx, &format!("{row}-tier1-above"))
    });
    // Half-filled: every box is required, and the save is blocked.
    shell.type_over(cx, &format!("{row}-tier1-above"), "50000");
    shell.wait(cx, "the tier errors", |s, cx| {
        s.has(cx, &format!("{row}-error"))
    });
    shell.click(cx, "prefs-pricing-save");
    cx.run_until_parked();
    assert!(config_json(&file)["pricing"].get(prefix).is_none());
    for (field, value) in [
        ("input", "1"),
        ("output", "2"),
        ("cache_read", "0.1"),
        ("cache_write", "3"),
        ("cache_write_1h", "4"),
    ] {
        shell.type_over(cx, &format!("{row}-tier1-{field}"), value);
    }
    // The same threshold twice is named, too.
    shell.type_over(cx, &format!("{row}-tier1-above"), &first.to_string());
    shell.wait(cx, "the duplicate", |s, cx| {
        s.has(cx, &format!("{row}-error"))
    });
    shell.type_over(cx, &format!("{row}-tier1-above"), "50000");
    shell.wait(cx, "no error", |s, cx| !s.has(cx, &format!("{row}-error")));
    shell.click(cx, "prefs-pricing-save");
    shell.saved(cx);
    let saved = config_json(&file)["pricing"][prefix].clone();
    assert_eq!(thresholds(&saved), [50_000, first]);
    assert_eq!(saved["tiers"][0]["cache_read"], 0.1);
    assert_eq!(saved["input"], built_in.input, "untouched rates stay");
    // Reloaded: the saved tiers are the row's own now, clean.
    shell.wait(cx, "the reload", |s, cx| {
        s.has(cx, &format!("{row}-tier1-above"))
            && s.main.read_with(cx, |m, _| {
                m.prefs()
                    .pricing()
                    .prices()
                    .iter()
                    .any(|p| p.prefix == prefix && p.value.is_some())
            })
    });

    // Remove the first tier: the other stays, and the file follows.
    shell.click(cx, &format!("{row}-tier0-remove"));
    shell.wait(cx, "one tier left", |s, cx| {
        !s.has(cx, &format!("{row}-tier1-above"))
    });
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "one tier in the file", |_, _| {
        thresholds(&config_json(&file)["pricing"][prefix]) == [first]
    });

    // A configured row with no tiers gets one; removing it flattens the row.
    shell.click(cx, "prefs-price-mine-tier-add");
    shell.wait(cx, "mine's tier", |s, cx| {
        s.has(cx, "prefs-price-mine-tier0-above")
    });
    shell.type_over(cx, "prefs-price-mine-tier0-above", "200000");
    for field in [
        "input",
        "output",
        "cache_read",
        "cache_write",
        "cache_write_1h",
    ] {
        shell.type_over(cx, &format!("prefs-price-mine-tier0-{field}"), "9");
    }
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "mine's tier in the file", |_, _| {
        thresholds(&config_json(&file)["pricing"]["mine"]) == [200_000]
    });
    assert_eq!(config_json(&file)["pricing"]["mine"]["output"], 2.0);
    shell.wait(cx, "mine reloaded", |s, cx| {
        s.has(cx, "prefs-price-mine-tier0-remove")
            && s.main.read_with(cx, |m, _| {
                *m.prefs().pricing().status() == naru_desktop::prefs::Save::Saved
            })
    });
    shell.click(cx, "prefs-price-mine-tier0-remove");
    shell.wait(cx, "mine flat", |s, cx| {
        !s.has(cx, "prefs-price-mine-tier0-above")
    });
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "mine flat in the file", |_, _| {
        let mine = config_json(&file)["pricing"]["mine"].clone();
        mine["output"] == 2.0 && thresholds(&mine).is_empty()
    });

    // A new prefix takes tiers in the same save.
    shell.click(cx, "prefs-price-add");
    shell.wait(cx, "the new row", |s, cx| {
        s.has(cx, "prefs-price-new1-prefix")
    });
    shell.type_over(cx, "prefs-price-new1-prefix", "fresh-model");
    for (field, value) in [
        ("input", "1"),
        ("output", "2"),
        ("cache_read", "3"),
        ("cache_write", "4"),
        ("cache_write_1h", "5"),
    ] {
        shell.type_over(cx, &format!("prefs-price-new1-{field}"), value);
    }
    shell.click(cx, "prefs-price-new1-tier-add");
    shell.wait(cx, "the new row's tier", |s, cx| {
        s.has(cx, "prefs-price-new1-tier0-above")
    });
    shell.click(cx, "prefs-price-new1-tier-add");
    shell.wait(cx, "the new row's second tier", |s, cx| {
        s.has(cx, "prefs-price-new1-tier1-above")
    });
    shell.type_over(cx, "prefs-price-new1-tier0-above", "300");
    shell.type_over(cx, "prefs-price-new1-tier1-above", "100");
    for i in 0..2 {
        for field in [
            "input",
            "output",
            "cache_read",
            "cache_write",
            "cache_write_1h",
        ] {
            shell.type_over(cx, &format!("prefs-price-new1-tier{i}-{field}"), "7");
        }
    }
    shell.wait(cx, "no errors", |s, cx| !s.has(cx, "prefs-pricing-errors"));
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "the new row in the file", |_, _| {
        thresholds(&config_json(&file)["pricing"]["fresh-model"]) == [100, 300]
    });
    shell.wait(cx, "the row", |s, cx| {
        s.has(cx, "prefs-price-fresh-model-tier1-above") && !s.has(cx, "prefs-price-new1-prefix")
    });

    // The row's reset drops the override, tiers and all.
    shell.click(cx, "prefs-price-fresh-model-clear");
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "the row removed", |_, _| {
        config_json(&file)["pricing"].get("fresh-model").is_none()
    });
}
