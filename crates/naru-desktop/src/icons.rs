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
    // Naru's own glyphs (task 2988), see [`Glyph`].
    "naru/alarm.svg",
    "naru/ambient.svg",
    "naru/clear.svg",
    "naru/detach.svg",
    "naru/end.svg",
    "naru/fit-view.svg",
    "naru/header-pause.svg",
    "naru/header-resume.svg",
    "naru/live-wave.svg",
    "naru/maximize.svg",
    "naru/mic.svg",
    "naru/mic-slashed.svg",
    "naru/paperclip.svg",
    "naru/pen.svg",
    "naru/pin.svg",
    "naru/pin-filled.svg",
    "naru/plus.svg",
    "naru/restore.svg",
    "naru/send.svg",
    "naru/sliders.svg",
    "naru/speaker.svg",
    "naru/speaker-muted.svg",
    "naru/undo.svg",
    // The workflow builder's node-kind icons (`WorkflowIcon.tsx`).
    "naru/wf-trigger.svg",
    "naru/wf-schedule.svg",
    "naru/wf-webhook.svg",
    "naru/wf-task-event.svg",
    "naru/wf-file-watch.svg",
    "naru/wf-prompt.svg",
    "naru/wf-agent.svg",
    "naru/wf-cli.svg",
    "naru/wf-script.svg",
    "naru/wf-branch.svg",
    "naru/wf-decide.svg",
    "naru/wf-switch.svg",
    "naru/wf-parse-json.svg",
    "naru/wf-mapfilter.svg",
    "naru/wf-parallel.svg",
    "naru/wf-join.svg",
    "naru/wf-delay.svg",
    "naru/wf-gate.svg",
    "naru/wf-task.svg",
    "naru/wf-http.svg",
    "naru/wf-notify.svg",
    "naru/wf-board.svg",
    "naru/wf-memory.svg",
    "naru/wf-comment.svg",
    "naru/wf-verify.svg",
    "naru/wf-file.svg",
    "naru/wf-git.svg",
    "naru/wf-subworkflow.svg",
    "naru/wf-trycatch.svg",
    "naru/wf-retry.svg",
    "naru/wf-foreach.svg",
    "naru/wf-variable.svg",
    "naru/wf-output.svg",
    "naru/wf-play.svg",
    "naru/transport-stop.svg",
    "naru/transport-pause.svg",
    "naru/transport-rewind.svg",
    "naru/transport-pending.svg",
);

/// The web app's drawn icons (task 2988): each the same SVG as the web's
/// inline one (`LiveHub.tsx`, `LiveOrb.tsx`, `LiveBoardPanel.tsx`,
/// `WorkflowIcon.tsx`, `AgentSidebar.tsx`'s alarm; `fit-view` is React Flow's
/// `FitViewIcon`, filled), with the CSS that
/// strokes it (`.live-icon-mark`: 2 units, round caps and joins) written into
/// the file, under `assets/icons/naru/`. Painted in the text colour, like the
/// web's `currentColor`; the control keeps its accessible label. The one
/// glyph not from the web is `paperclip` (lucide, ISC), for the composer's
/// Attach, which the web does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Alarm,
    Ambient,
    Clear,
    Detach,
    End,
    FitView,
    HeaderPause,
    HeaderResume,
    LiveWave,
    Maximize,
    Mic,
    MicSlashed,
    Paperclip,
    Pen,
    Pin,
    PinFilled,
    Plus,
    Restore,
    Send,
    Sliders,
    Speaker,
    SpeakerMuted,
    Undo,
    WfTrigger,
    WfSchedule,
    WfWebhook,
    WfTaskEvent,
    WfFileWatch,
    WfPrompt,
    WfAgent,
    WfCli,
    WfScript,
    WfBranch,
    WfDecide,
    WfSwitch,
    WfParseJson,
    WfMapfilter,
    WfParallel,
    WfJoin,
    WfDelay,
    WfGate,
    WfTask,
    WfHttp,
    WfNotify,
    WfBoard,
    WfMemory,
    WfComment,
    WfVerify,
    WfFile,
    WfGit,
    WfSubworkflow,
    WfTrycatch,
    WfRetry,
    WfForeach,
    WfVariable,
    WfOutput,
    WfPlay,
    // The inbox read-aloud transport (task 2994, `InboxView.tsx`'s
    // `TransportIcon`s); its play is the same polygon as [`Glyph::WfPlay`].
    TransportStop,
    TransportPause,
    TransportRewind,
    TransportPending,
}

impl Glyph {
    /// Every glyph, for the bundling test.
    pub const ALL: &[Glyph] = &[
        Glyph::Alarm,
        Glyph::Ambient,
        Glyph::Clear,
        Glyph::Detach,
        Glyph::End,
        Glyph::FitView,
        Glyph::HeaderPause,
        Glyph::HeaderResume,
        Glyph::LiveWave,
        Glyph::Maximize,
        Glyph::Mic,
        Glyph::MicSlashed,
        Glyph::Paperclip,
        Glyph::Pen,
        Glyph::Pin,
        Glyph::PinFilled,
        Glyph::Plus,
        Glyph::Restore,
        Glyph::Send,
        Glyph::Sliders,
        Glyph::Speaker,
        Glyph::SpeakerMuted,
        Glyph::Undo,
        Glyph::WfTrigger,
        Glyph::WfSchedule,
        Glyph::WfWebhook,
        Glyph::WfTaskEvent,
        Glyph::WfFileWatch,
        Glyph::WfPrompt,
        Glyph::WfAgent,
        Glyph::WfCli,
        Glyph::WfScript,
        Glyph::WfBranch,
        Glyph::WfDecide,
        Glyph::WfSwitch,
        Glyph::WfParseJson,
        Glyph::WfMapfilter,
        Glyph::WfParallel,
        Glyph::WfJoin,
        Glyph::WfDelay,
        Glyph::WfGate,
        Glyph::WfTask,
        Glyph::WfHttp,
        Glyph::WfNotify,
        Glyph::WfBoard,
        Glyph::WfMemory,
        Glyph::WfComment,
        Glyph::WfVerify,
        Glyph::WfFile,
        Glyph::WfGit,
        Glyph::WfSubworkflow,
        Glyph::WfTrycatch,
        Glyph::WfRetry,
        Glyph::WfForeach,
        Glyph::WfVariable,
        Glyph::WfOutput,
        Glyph::WfPlay,
        Glyph::TransportStop,
        Glyph::TransportPause,
        Glyph::TransportRewind,
        Glyph::TransportPending,
    ];

    /// Its path in [`ICONS`].
    pub fn path(self) -> &'static str {
        match self {
            Glyph::Alarm => "icons/naru/alarm.svg",
            Glyph::Ambient => "icons/naru/ambient.svg",
            Glyph::Clear => "icons/naru/clear.svg",
            Glyph::Detach => "icons/naru/detach.svg",
            Glyph::End => "icons/naru/end.svg",
            Glyph::FitView => "icons/naru/fit-view.svg",
            Glyph::HeaderPause => "icons/naru/header-pause.svg",
            Glyph::HeaderResume => "icons/naru/header-resume.svg",
            Glyph::LiveWave => "icons/naru/live-wave.svg",
            Glyph::Maximize => "icons/naru/maximize.svg",
            Glyph::Mic => "icons/naru/mic.svg",
            Glyph::MicSlashed => "icons/naru/mic-slashed.svg",
            Glyph::Paperclip => "icons/naru/paperclip.svg",
            Glyph::Pen => "icons/naru/pen.svg",
            Glyph::Pin => "icons/naru/pin.svg",
            Glyph::PinFilled => "icons/naru/pin-filled.svg",
            Glyph::Plus => "icons/naru/plus.svg",
            Glyph::Restore => "icons/naru/restore.svg",
            Glyph::Send => "icons/naru/send.svg",
            Glyph::Sliders => "icons/naru/sliders.svg",
            Glyph::Speaker => "icons/naru/speaker.svg",
            Glyph::SpeakerMuted => "icons/naru/speaker-muted.svg",
            Glyph::Undo => "icons/naru/undo.svg",
            Glyph::WfTrigger => "icons/naru/wf-trigger.svg",
            Glyph::WfSchedule => "icons/naru/wf-schedule.svg",
            Glyph::WfWebhook => "icons/naru/wf-webhook.svg",
            Glyph::WfTaskEvent => "icons/naru/wf-task-event.svg",
            Glyph::WfFileWatch => "icons/naru/wf-file-watch.svg",
            Glyph::WfPrompt => "icons/naru/wf-prompt.svg",
            Glyph::WfAgent => "icons/naru/wf-agent.svg",
            Glyph::WfCli => "icons/naru/wf-cli.svg",
            Glyph::WfScript => "icons/naru/wf-script.svg",
            Glyph::WfBranch => "icons/naru/wf-branch.svg",
            Glyph::WfDecide => "icons/naru/wf-decide.svg",
            Glyph::WfSwitch => "icons/naru/wf-switch.svg",
            Glyph::WfParseJson => "icons/naru/wf-parse-json.svg",
            Glyph::WfMapfilter => "icons/naru/wf-mapfilter.svg",
            Glyph::WfParallel => "icons/naru/wf-parallel.svg",
            Glyph::WfJoin => "icons/naru/wf-join.svg",
            Glyph::WfDelay => "icons/naru/wf-delay.svg",
            Glyph::WfGate => "icons/naru/wf-gate.svg",
            Glyph::WfTask => "icons/naru/wf-task.svg",
            Glyph::WfHttp => "icons/naru/wf-http.svg",
            Glyph::WfNotify => "icons/naru/wf-notify.svg",
            Glyph::WfBoard => "icons/naru/wf-board.svg",
            Glyph::WfMemory => "icons/naru/wf-memory.svg",
            Glyph::WfComment => "icons/naru/wf-comment.svg",
            Glyph::WfVerify => "icons/naru/wf-verify.svg",
            Glyph::WfFile => "icons/naru/wf-file.svg",
            Glyph::WfGit => "icons/naru/wf-git.svg",
            Glyph::WfSubworkflow => "icons/naru/wf-subworkflow.svg",
            Glyph::WfTrycatch => "icons/naru/wf-trycatch.svg",
            Glyph::WfRetry => "icons/naru/wf-retry.svg",
            Glyph::WfForeach => "icons/naru/wf-foreach.svg",
            Glyph::WfVariable => "icons/naru/wf-variable.svg",
            Glyph::WfOutput => "icons/naru/wf-output.svg",
            Glyph::WfPlay => "icons/naru/wf-play.svg",
            Glyph::TransportStop => "icons/naru/transport-stop.svg",
            Glyph::TransportPause => "icons/naru/transport-pause.svg",
            Glyph::TransportRewind => "icons/naru/transport-rewind.svg",
            Glyph::TransportPending => "icons/naru/transport-pending.svg",
        }
    }

    /// The web's `KindIcon` of a workflow node kind; a break or make has none.
    pub fn for_kind(kind: naru::core::WorkflowNodeKind) -> Option<Glyph> {
        use naru::core::WorkflowNodeKind as K;
        Some(match kind {
            K::Trigger => Glyph::WfTrigger,
            K::Schedule => Glyph::WfSchedule,
            K::Webhook => Glyph::WfWebhook,
            K::TaskEvent => Glyph::WfTaskEvent,
            K::FileWatch => Glyph::WfFileWatch,
            K::Prompt => Glyph::WfPrompt,
            K::Agent => Glyph::WfAgent,
            K::Cli => Glyph::WfCli,
            K::Script => Glyph::WfScript,
            K::Branch => Glyph::WfBranch,
            K::Decide => Glyph::WfDecide,
            K::Switch => Glyph::WfSwitch,
            K::ParseJson => Glyph::WfParseJson,
            K::MapFilter => Glyph::WfMapfilter,
            K::Parallel => Glyph::WfParallel,
            K::Join => Glyph::WfJoin,
            K::Delay => Glyph::WfDelay,
            K::Gate => Glyph::WfGate,
            K::Task => Glyph::WfTask,
            K::Http => Glyph::WfHttp,
            K::Notify => Glyph::WfNotify,
            K::Board => Glyph::WfBoard,
            K::Memory => Glyph::WfMemory,
            K::Comment => Glyph::WfComment,
            K::Verify => Glyph::WfVerify,
            K::File => Glyph::WfFile,
            K::Git => Glyph::WfGit,
            K::Subworkflow => Glyph::WfSubworkflow,
            K::Trycatch => Glyph::WfTrycatch,
            K::Retry => Glyph::WfRetry,
            K::ForEach => Glyph::WfForeach,
            K::Variable => Glyph::WfVariable,
            K::Output => Glyph::WfOutput,
            _ => return None,
        })
    }

    /// The glyph at `size` pixels square in the current text colour.
    pub fn icon(self, size: f32) -> gpui_component::Icon {
        use gpui::{Styled, px};
        gpui_component::Icon::empty()
            .path(self.path())
            .size(px(size))
    }
}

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

    #[test]
    fn every_glyph_is_bundled() {
        for g in Glyph::ALL {
            let svg = Assets.load(g.path()).unwrap();
            assert!(
                svg.is_some_and(|s| s.starts_with(b"<svg")),
                "{g:?} is not bundled"
            );
        }
    }

    #[test]
    fn every_palette_kind_has_an_icon() {
        for k in crate::wf_model::NODE_KINDS {
            assert!(Glyph::for_kind(k.kind).is_some(), "{:?}", k.kind);
        }
    }
}
