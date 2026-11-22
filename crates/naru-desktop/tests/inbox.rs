//! Headless (GPUI TestPlatform) checks of the inbox screen (task 2895): the
//! three views, opening an item, the dwell that marks it read, and archive,
//! put back, assign and delete landing in the db. Elements are found by the
//! ids the live check (`scripts/desktop-inbox-live.sh`) reads from the
//! accessibility tree.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{ArchiveOutcome, InboxKind, Priority, Status, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::inbox::{READ_DWELL, View};
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Project 1 with task 1, and one inbox item per body (ids 1, 2, …) from it.
fn seed(db: &Path, bodies: &[&str]) -> Store {
    let mut store = Store::open(db).unwrap();
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let task = store
        .create_task(
            project.id,
            "origin",
            Priority::Medium,
            &[],
            None,
            None,
            None,
            Some(Status::Todo),
        )
        .unwrap();
    for body in bodies {
        store
            .create_inbox_item(Some("agent"), body, InboxKind::ChangeRequest, task.id)
            .unwrap();
    }
    store
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "inbox".into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.to_path_buf()), layout).expect("open the main window")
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

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn ready(&self, cx: &mut TestAppContext, items: usize) {
        self.wait(cx, "the inbox", |s, cx| {
            s.main.read_with(cx, |m, _| m.inbox().item_count()) == Some(items)
                && s.find(cx, "inbox-tab-new").is_some()
        });
    }

    fn open_item(&self, cx: &mut TestAppContext) -> Option<i64> {
        self.main.read_with(cx, |m, _| m.inbox().open_item())
    }
}

#[gpui::test]
fn the_views_split_the_list_and_another_process_moves_an_item(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &["fresh", "seen", "set aside"]);
    store.mark_inbox_item_read(2).unwrap();
    store.set_inbox_item_archived(3, true, None, None).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 3);
    shell.wait(cx, "item 1 in New", |s, cx| {
        s.find(cx, "inbox-item-1").is_some()
    });
    assert!(shell.find(cx, "inbox-item-2").is_none());
    assert!(shell.find(cx, "inbox-item-3").is_none());

    shell.click(cx, "inbox-tab-read");
    shell.wait(cx, "item 2 in Read", |s, cx| {
        s.find(cx, "inbox-item-2").is_some() && s.find(cx, "inbox-item-1").is_none()
    });
    shell.click(cx, "inbox-tab-archived");
    shell.wait(cx, "item 3 in Archived", |s, cx| {
        s.find(cx, "inbox-item-3").is_some()
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.inbox().view()),
        View::Archived
    );

    // The CLI (another connection) archives item 1: it shows here.
    store.set_inbox_item_archived(1, true, None, None).unwrap();
    shell.wait(cx, "item 1 in Archived", |s, cx| {
        s.find(cx, "inbox-item-1").is_some()
    });
}

#[gpui::test]
fn an_item_held_open_past_the_dwell_is_read_and_stays_until_closed(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["# Heading\n\nread me"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1);
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "the body", |s, cx| s.find(cx, "inbox-body").is_some());
    assert_eq!(shell.open_item(cx), Some(1));
    assert!(
        store.get_inbox_item(1).unwrap().read_at.is_none(),
        "a click is not a read"
    );

    cx.executor()
        .advance_clock(READ_DWELL + Duration::from_millis(100));
    shell.wait(cx, "the read mark", |_, _| {
        store.get_inbox_item(1).unwrap().read_at.is_some()
    });
    // Read now, but still on New while it is open.
    shell.wait(cx, "the reload", |s, cx| {
        s.main.read_with(cx, |m, _| m.inbox().item_count()) == Some(1)
    });
    assert!(shell.find(cx, "inbox-item-1").is_some());
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "it to leave New", |s, cx| {
        s.find(cx, "inbox-item-1").is_none()
    });
}

#[gpui::test]
fn closing_before_the_dwell_leaves_it_unread(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["glance"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1);
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "the body", |s, cx| s.find(cx, "inbox-body").is_some());
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "closed", |s, cx| s.find(cx, "inbox-body").is_none());
    cx.executor().advance_clock(READ_DWELL * 2);
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(store.get_inbox_item(1).unwrap().read_at.is_none());
}

#[gpui::test]
fn archive_put_back_assign_and_delete_write_through_the_store(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["archive me", "assign me", "delete me"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 3);

    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-archive").is_some());
    shell.click(cx, "inbox-archive");
    shell.wait(cx, "archived", |_, _| {
        store.get_inbox_item(1).unwrap().archived_at.is_some()
    });
    shell.wait(cx, "it to leave New", |s, cx| {
        s.find(cx, "inbox-item-1").is_none()
    });
    assert_eq!(shell.open_item(cx), None);

    shell.click(cx, "inbox-tab-archived");
    shell.wait(cx, "it in Archived", |s, cx| {
        s.find(cx, "inbox-item-1").is_some()
    });
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-archive").is_some());
    shell.click(cx, "inbox-archive");
    shell.wait(cx, "put back", |_, _| {
        store.get_inbox_item(1).unwrap().archived_at.is_none()
    });

    shell.click(cx, "inbox-tab-new");
    shell.wait(cx, "item 2", |s, cx| s.find(cx, "inbox-item-2").is_some());
    shell.click(cx, "inbox-item-2");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-assign").is_some());
    shell.click(cx, "inbox-assign");
    shell.wait(cx, "the picker", |s, cx| {
        s.find(cx, "inbox-assign-1").is_some()
    });
    shell.click(cx, "inbox-assign-1");
    shell.wait(cx, "converted", |_, _| {
        store.get_inbox_item(2).unwrap().converted_task_id.is_some()
    });
    let item = store.get_inbox_item(2).unwrap();
    assert_eq!(item.archive_outcome, Some(ArchiveOutcome::ConvertedToTask));
    let task = store.get_task(item.converted_task_id.unwrap()).unwrap();
    assert_eq!((task.project_id, task.status), (1, Status::Backlog));

    shell.wait(cx, "item 3", |s, cx| s.find(cx, "inbox-item-3").is_some());
    shell.click(cx, "inbox-item-3");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-delete").is_some());
    shell.click(cx, "inbox-delete");
    shell.wait(cx, "deleted", |_, _| store.get_inbox_item(3).is_err());
    shell.wait(cx, "it gone", |s, cx| s.find(cx, "inbox-item-3").is_none());
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.inbox().error().map(String::from)),
        None
    );
}

#[gpui::test]
fn reopening_restarts_the_dwell(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["again"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1);
    let settle = |cx: &mut TestAppContext| {
        for _ in 0..5 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(40));
        }
    };
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "the body", |s, cx| s.find(cx, "inbox-body").is_some());
    cx.executor().advance_clock(Duration::from_secs(2));
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "closed", |s, cx| s.find(cx, "inbox-body").is_none());
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "reopened", |s, cx| s.find(cx, "inbox-body").is_some());
    // The first opening's timer is due now; it must not count.
    cx.executor().advance_clock(Duration::from_millis(1500));
    settle(cx);
    assert!(
        store.get_inbox_item(1).unwrap().read_at.is_none(),
        "an earlier opening's dwell marked it"
    );
    cx.executor().advance_clock(Duration::from_secs(2));
    shell.wait(cx, "the read mark", |_, _| {
        store.get_inbox_item(1).unwrap().read_at.is_some()
    });
}

// --- read aloud (task 2994) ---------------------------------------------------

use naru_desktop::inbox_speech::{Deck, DeckFactory, SourceFactory, Tape};
use naru_desktop::prefs::voice_audio::{self, Next};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A mono 16 kHz WAV of `samples` samples.
fn wav(samples: u32) -> Vec<u8> {
    let data = samples * 2;
    let mut h = Vec::new();
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&16_000u32.to_le_bytes());
    h.extend_from_slice(&32_000u32.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    h.extend(std::iter::repeat_n(0x10u8, data as usize));
    h
}

/// The speech the tests inject: a source that holds its audio until `send`
/// (so "pending" can be seen), a deck that plays only while `run`, and the
/// ids asked for.
#[derive(Clone)]
struct Speech {
    send: Arc<AtomicBool>,
    run: Arc<AtomicBool>,
    asked: Arc<Mutex<Vec<i64>>>,
    refuse: Option<String>,
}

impl Speech {
    fn new() -> Speech {
        Speech {
            send: Arc::new(AtomicBool::new(false)),
            run: Arc::new(AtomicBool::new(false)),
            asked: Arc::default(),
            refuse: None,
        }
    }

    fn deck(&self) -> DeckFactory {
        let run = self.run.clone();
        Arc::new(move |tape: Arc<Mutex<Tape>>| {
            let (weak, run) = (Arc::downgrade(&tape), run.clone());
            drop(tape);
            std::thread::spawn(move || {
                while let Some(t) = weak.upgrade() {
                    if run.load(Ordering::SeqCst) {
                        let mut out = [0.0; 512];
                        t.lock().unwrap().fill(&mut out);
                    }
                    drop(t);
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            struct D;
            impl Deck for D {
                fn rate(&self) -> u32 {
                    16_000
                }
            }
            Ok(Box::new(D) as Box<dyn Deck>)
        })
    }

    fn source(&self) -> SourceFactory {
        let this = self.clone();
        Arc::new(move |id| {
            this.asked.lock().unwrap().push(id);
            let (send, refuse) = (this.send.clone(), this.refuse.clone());
            Box::new(move || {
                if let Some(why) = refuse {
                    return Err(why);
                }
                let mut body = Some(wav(16_000));
                Ok(Box::new(move || {
                    if !send.load(Ordering::SeqCst) {
                        return Next::Pending;
                    }
                    match body.take() {
                        Some(b) => Next::Chunk(b),
                        None => Next::End,
                    }
                }) as voice_audio::Source)
            })
        })
    }

    fn install(&self, shell: &Shell, cx: &mut TestAppContext) {
        let (deck, source) = (self.deck(), self.source());
        shell
            .main
            .update(cx, |m, _| m.set_inbox_speech(deck, source));
    }
}

impl Shell {
    fn speaking(&self, cx: &mut TestAppContext) -> Option<(i64, bool)> {
        self.main.read_with(cx, |m, _| m.inbox().speaking())
    }
}

#[gpui::test]
fn an_item_reads_aloud_with_pending_transport_pause_and_stop(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["hear me"]);
    let shell = open(cx, &db, tmp.path());
    let speech = Speech::new();
    speech.install(&shell, cx);
    shell.ready(cx, 1);

    shell.click(cx, "inbox-speak-1");
    shell.wait(cx, "pending", |s, cx| s.speaking(cx) == Some((1, false)));
    // The row's button is not the row: the item did not open.
    assert_eq!(shell.open_item(cx), None);
    assert!(shell.find(cx, "inbox-rewind").is_none(), "no transport yet");
    assert!(store.get_inbox_item(1).unwrap().read_at.is_none());

    speech.send.store(true, Ordering::SeqCst);
    shell.wait(cx, "sounding", |s, cx| {
        s.speaking(cx) == Some((1, true)) && s.find(cx, "inbox-pause").is_some()
    });
    assert!(shell.find(cx, "inbox-rewind").is_some());
    // Hearing it is reading it, and it stays on New while it is heard.
    shell.wait(cx, "the read mark", |_, _| {
        store.get_inbox_item(1).unwrap().read_at.is_some()
    });
    shell.wait(cx, "the reload", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.inbox().item_count() == Some(1))
    });
    assert!(shell.find(cx, "inbox-item-1").is_some());

    shell.click(cx, "inbox-pause");
    shell.wait(cx, "paused", |s, cx| {
        s.main.read_with(cx, |m, _| m.inbox().speech_paused())
    });
    shell.click(cx, "inbox-rewind");
    shell.click(cx, "inbox-pause");
    shell.wait(cx, "resumed", |s, cx| {
        !s.main.read_with(cx, |m, _| m.inbox().speech_paused())
    });

    shell.click(cx, "inbox-speak-1");
    shell.wait(cx, "stopped", |s, cx| {
        s.speaking(cx).is_none() && s.find(cx, "inbox-pause").is_none()
    });
    // Read now and no longer held: it leaves New.
    shell.wait(cx, "it to leave New", |s, cx| {
        s.find(cx, "inbox-item-1").is_none()
    });
}

#[gpui::test]
fn read_all_speaks_the_new_items_oldest_first_then_stops(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &["one", "two", "three"]);
    store.mark_inbox_item_read(2).unwrap();
    let shell = open(cx, &db, tmp.path());
    let speech = Speech::new();
    speech.send.store(true, Ordering::SeqCst);
    speech.run.store(true, Ordering::SeqCst);
    speech.install(&shell, cx);
    shell.ready(cx, 3);

    shell.click(cx, "inbox-readall");
    shell.wait(cx, "the run to finish", |s, cx| {
        s.speaking(cx).is_none() && speech.asked.lock().unwrap().len() == 2
    });
    assert_eq!(
        *speech.asked.lock().unwrap(),
        [1, 3],
        "unread, oldest first"
    );
    assert!(store.get_inbox_item(3).unwrap().read_at.is_some());
    // Nothing unread is left, so the button goes.
    shell.wait(cx, "the button to go", |s, cx| {
        s.find(cx, "inbox-readall").is_none()
    });
}

#[gpui::test]
fn a_refused_read_says_why_on_its_row(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db, &["say it"]);
    let shell = open(cx, &db, tmp.path());
    let mut speech = Speech::new();
    speech.refuse = Some("speech synthesis is not installed".into());
    speech.install(&shell, cx);
    shell.ready(cx, 1);

    shell.click(cx, "inbox-speak-1");
    shell.wait(cx, "the error", |s, cx| {
        s.find(cx, "inbox-speak-error").is_some()
    });
    assert_eq!(shell.speaking(cx), None);
    assert_eq!(
        shell.main.read_with(cx, |m, _| m
            .inbox()
            .speak_error()
            .map(|(id, e)| (id, e.to_string()))),
        Some((1, "speech synthesis is not installed".to_string()))
    );
}
