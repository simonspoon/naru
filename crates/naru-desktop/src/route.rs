//! The screens the nav can open (task 2893), named as the web UI's routes
//! are, and the project list the nav and the switcher show.

use naru::core::Project;

/// The global screens, in nav order: route, label.
pub const GLOBALS: [(&str, &str); 10] = [
    ("dashboard", "Dashboard"),
    ("inbox", "Inbox"),
    ("terminal", "Terminal"),
    ("kb", "Knowledge base"),
    ("live", "Live"),
    ("ambient", "Ambient"),
    ("library", "Library"),
    ("workflows", "Workflows"),
    ("agent-watcher", "Agent watcher"),
    ("settings", "Settings"),
];

/// A project's tabs, in tab-row order (the web's `PANE_TABS`, Dashboard
/// first): route suffix, label. The board is the bare route (`projects/<id>`);
/// every other tab is `projects/<id>/<tab>`.
pub const PROJECT_TABS: [(&str, &str); 8] = [
    ("dashboard", "Dashboard"),
    ("", "Board"),
    ("workflows", "Workflows"),
    ("git", "Git"),
    ("files", "Files"),
    ("artifacts", "Artifacts"),
    ("terminal", "Terminal"),
    ("settings", "Settings"),
];

/// The global Settings screen's tabs (`frontend/src/settingsTab.ts`, minus
/// `gestures`, the old Mac app's camera), in tab-row order: route suffix,
/// label. `hooks` is the bare `settings` route; every other tab is
/// `settings/<tab>`.
pub const SETTINGS_TABS: [(&str, &str); 7] = [
    ("hooks", "Hooks"),
    ("keyboard", "Keyboard"),
    ("appearance", "Appearance"),
    ("voice", "Voice"),
    ("memory", "Memory"),
    ("pricing", "Pricing"),
    ("system", "System"),
];

/// The tab a `settings` or `settings/<segment>` route is on, or `None` for
/// any other route. As `settingsTabFromPath`: an unknown segment (a stale
/// link) is the first tab, and a segment matches case-insensitively.
pub fn settings_tab(route: &str) -> Option<&'static str> {
    let first = SETTINGS_TABS[0].0;
    if route == "settings" {
        return Some(first);
    }
    let seg = route.strip_prefix("settings/")?;
    if seg.is_empty() || seg.contains('/') {
        return None;
    }
    let seg = seg.to_lowercase();
    Some(
        SETTINGS_TABS
            .iter()
            .find(|(t, _)| *t == seg)
            .map_or(first, |(t, _)| *t),
    )
}

/// The route of Settings tab `tab`: the first tab is the bare route, as the
/// web's `settingsTabHref`.
pub fn settings_tab_route(tab: &str) -> String {
    if tab == SETTINGS_TABS[0].0 {
        "settings".to_string()
    } else {
        format!("settings/{tab}")
    }
}

/// The Library screen's tabs (`frontend/src/libraryTab.ts`), in tab-row order:
/// route suffix, label. `claude-code` is the bare `library` route; every other
/// tab is `library/<tab>`.
pub const LIBRARY_TABS: [(&str, &str); 3] = [
    ("claude-code", "Claude Code"),
    ("scripts", "Scripts"),
    ("workflows", "Workflows"),
];

/// Where a Library route is: a tab, and for a detached script run
/// (`library/scripts/runs/<id>`) the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LibraryRoute {
    pub tab: &'static str,
    pub run: Option<i64>,
}

/// The Library position of `route`, or `None` for any other route. As
/// `libraryRouteFromPath`: `library/scripts/runs/<digits>` is a run inside the
/// Scripts tab, an unknown segment (a stale link) is the first tab, and a
/// segment matches case-insensitively.
pub fn library_route(route: &str) -> Option<LibraryRoute> {
    let rest = route.strip_prefix("library")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() {
        return Some(LibraryRoute {
            tab: LIBRARY_TABS[0].0,
            run: None,
        });
    }
    let rest = rest.strip_prefix('/')?;
    if let Some(id) = rest.strip_prefix("scripts/runs/")
        && !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(LibraryRoute {
            tab: "scripts",
            run: id.parse().ok(),
        });
    }
    if rest.is_empty() || rest.contains('/') {
        return None;
    }
    let seg = rest.to_lowercase();
    Some(LibraryRoute {
        tab: LIBRARY_TABS
            .iter()
            .find(|(t, _)| *t == seg)
            .map_or(LIBRARY_TABS[0].0, |(t, _)| *t),
        run: None,
    })
}

/// The route of Library tab `tab`: the first tab is the bare route
/// (`libraryTabHref`).
pub fn library_tab_route(tab: &str) -> String {
    if tab == LIBRARY_TABS[0].0 {
        "library".to_string()
    } else {
        format!("library/{tab}")
    }
}

/// The route of one detached script run (`libraryRunHref`).
pub fn library_run_route(run: i64) -> String {
    format!("library/scripts/runs/{run}")
}

/// Where a Workflows route is (`workflowOverview.ts`'s `workflowHref` and
/// `workflowsListHref` name them): the global overview, a project's list, or
/// one workflow's builder (global, or inside its project). The Library's
/// Workflows tab (`library/workflows`) is a Library route, not one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkflowsAt {
    Overview,
    List(i64),
    Builder { project: Option<i64>, id: i64 },
}

fn digits(s: &str) -> Option<i64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// The Workflows position of `route`: `workflows`, `workflows/<id>`,
/// `projects/<id>/workflows` or `projects/<id>/workflows/<id>`; `None` for any
/// other route.
pub fn workflows_route(route: &str) -> Option<WorkflowsAt> {
    if route == "workflows" {
        return Some(WorkflowsAt::Overview);
    }
    if let Some(id) = route.strip_prefix("workflows/") {
        return Some(WorkflowsAt::Builder {
            project: None,
            id: digits(id)?,
        });
    }
    let rest = route.strip_prefix("projects/")?;
    let (project, rest) = rest.split_once('/')?;
    let project = digits(project)?;
    match rest.strip_prefix("workflows")? {
        "" => Some(WorkflowsAt::List(project)),
        id => Some(WorkflowsAt::Builder {
            project: Some(project),
            id: digits(id.strip_prefix('/')?)?,
        }),
    }
}

/// The route of workflow `id`: inside its project, or the global builder
/// (`workflowHref`).
pub fn workflow_route(project: Option<i64>, id: i64) -> String {
    match project {
        Some(p) => format!("projects/{p}/workflows/{id}"),
        None => format!("workflows/{id}"),
    }
}

/// The list a builder's back arrow returns to (`workflowsListHref`).
pub fn workflows_list_route(project: Option<i64>) -> String {
    match project {
        Some(p) => format!("projects/{p}/workflows"),
        None => "workflows".to_string(),
    }
}

pub fn project_route(id: i64) -> String {
    format!("projects/{id}")
}

/// The route segment of a project's create-task form (`#/projects/<id>/create-task`).
pub const CREATE_TASK: &str = "create-task";

/// The project whose create-task form `route` opens, if it is one.
pub fn create_task_project(route: &str) -> Option<i64> {
    let rest = route.strip_prefix("projects/")?;
    let (id, tab) = rest.split_once('/')?;
    (tab == CREATE_TASK).then(|| digits(id)).flatten()
}

/// The route of project `id`'s create-task form.
pub fn create_task_route(id: i64) -> String {
    format!("projects/{id}/{CREATE_TASK}")
}

/// The route of tab `tab` of project `id`; `""` is the board.
pub fn project_tab_route(id: i64, tab: &str) -> String {
    if tab.is_empty() {
        project_route(id)
    } else {
        format!("projects/{id}/{tab}")
    }
}

/// The nav row a route belongs to: a project's tabs all sit on its row, and
/// so do Settings' (`nav-settings`) and the Library's (`nav-library`).
pub fn nav_route(route: &str) -> String {
    match project_id(route) {
        Some(id) => project_route(id),
        None if settings_tab(route).is_some() => "settings".to_string(),
        None if library_route(route).is_some() => "library".to_string(),
        None if workflows_route(route).is_some() => "workflows".to_string(),
        None => route.to_string(),
    }
}

/// The accessibility id of a route's nav row: `nav-<route>`, and
/// `nav-project-<id>` for a project.
pub fn nav_id(route: &str) -> String {
    match project_id(route) {
        Some(id) => format!("nav-project-{id}"),
        None => format!("nav-{}", nav_route(route)),
    }
}

/// The id in a `projects/<id>` or `projects/<id>/<tab>` route.
pub fn project_id(route: &str) -> Option<i64> {
    let rest = route.strip_prefix("projects/")?;
    rest.split('/').next()?.parse().ok()
}

/// The tab of a project route: `""` for the board, else one of
/// [`PROJECT_TABS`]. `None` for a route that is no project's or names a tab
/// this build does not have.
pub fn project_tab(route: &str) -> Option<&str> {
    let rest = route.strip_prefix("projects/")?;
    let (id, tab) = match rest.split_once('/') {
        Some((id, tab)) if !tab.is_empty() => (id, tab),
        Some(_) => return None,
        None => (rest, ""),
    };
    id.parse::<i64>().ok()?;
    // A workflow's builder is still the Workflows tab.
    if matches!(workflows_route(route), Some(WorkflowsAt::Builder { .. })) {
        return Some("workflows");
    }
    // The create-task form opens over the board (`lastView.ts`: board).
    if tab == CREATE_TASK {
        return Some("");
    }
    PROJECT_TABS
        .iter()
        .find(|(t, _)| *t == tab)
        .map(|(t, _)| *t)
}

/// What the center shows for `route`: the global's label, or the project's
/// name. `None` for a route this build has no screen for, and for a project
/// that is not in `projects`.
pub fn title(route: &str, projects: &[Project]) -> Option<String> {
    if let Some((_, label)) = GLOBALS.iter().find(|(r, _)| *r == route) {
        return Some((*label).to_string());
    }
    if settings_tab(route).is_some() {
        return Some("Settings".to_string());
    }
    if library_route(route).is_some() {
        return Some("Library".to_string());
    }
    if matches!(
        workflows_route(route),
        Some(WorkflowsAt::Builder { project: None, .. })
    ) {
        return Some("Workflows".to_string());
    }
    let id = project_id(route)?;
    projects.iter().find(|p| p.id == id).map(|p| p.name.clone())
}

/// The route to open: `saved` while it is known, else the dashboard. Until
/// the projects have loaded (`None`) a saved project route is trusted.
pub fn effective(saved: &str, projects: Option<&[Project]>) -> String {
    let known = match (project_id(saved), projects) {
        (Some(_), _) if project_tab(saved).is_none() => false,
        (Some(id), Some(projects)) => projects.iter().any(|p| p.id == id),
        (Some(_), None) => true,
        (None, _) => {
            GLOBALS.iter().any(|(r, _)| *r == saved)
                || settings_tab(saved).is_some()
                || library_route(saved).is_some()
                || workflows_route(saved).is_some()
        }
    };
    if known {
        saved.to_string()
    } else {
        crate::layout::FIRST_SCREEN.to_string()
    }
}

/// Every nav row as (route, label): the globals, then the projects.
pub fn entries(projects: &[Project]) -> Vec<(String, String)> {
    GLOBALS
        .iter()
        .map(|(r, l)| ((*r).to_string(), (*l).to_string()))
        .chain(
            projects
                .iter()
                .map(|p| (project_route(p.id), p.name.clone())),
        )
        .collect()
}

/// The projects whose name contains `query`, ignoring case.
pub fn matching<'a>(projects: &'a [Project], query: &str) -> Vec<&'a Project> {
    let query = query.to_lowercase();
    projects
        .iter()
        .filter(|p| p.name.to_lowercase().contains(&query))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Projects named `names`, from a real store (ids 1, 2, …).
    fn projects(names: &[&str]) -> Vec<Project> {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = naru::core::Store::open(&tmp.path().join("naru.db")).unwrap();
        for name in names {
            store.create_project(name, None, None, None, None).unwrap();
        }
        store.list_projects().unwrap()
    }

    #[test]
    fn a_saved_route_survives_only_while_its_screen_exists() {
        let projects = projects(&["Zero", "Alpha"]);
        assert_eq!(effective("inbox", Some(&projects)), "inbox");
        assert_eq!(effective("projects/2", Some(&projects)), "projects/2");
        assert_eq!(effective("projects/9", Some(&projects)), "dashboard");
        assert_eq!(effective("projects/9", None), "projects/9");
        assert_eq!(effective("mystery", Some(&projects)), "dashboard");
        assert_eq!(title("projects/2", &projects).as_deref(), Some("Alpha"));
        assert_eq!(title("kb", &projects).as_deref(), Some("Knowledge base"));
        assert_eq!(effective("terminal", Some(&projects)), "terminal");
        assert_eq!(title("terminal", &projects).as_deref(), Some("Terminal"));
        assert_eq!(nav_id("terminal"), "nav-terminal");
        assert_eq!(title("projects/9", &projects), None);
    }

    #[test]
    fn a_project_route_has_an_id_and_a_known_tab() {
        assert_eq!(project_id("projects/2"), Some(2));
        assert_eq!(project_id("projects/2/artifacts"), Some(2));
        assert_eq!(project_id("projects/x/artifacts"), None);
        assert_eq!(project_id("inbox"), None);
        assert_eq!(project_tab("projects/2"), Some(""));
        assert_eq!(project_tab("projects/2/artifacts"), Some("artifacts"));
        assert_eq!(project_tab("projects/2/mystery"), None);
        assert_eq!(project_tab("projects/2/dashboard"), Some("dashboard"));
        assert_eq!(project_tab("projects/2/git"), Some("git"));
        assert_eq!(project_tab("projects/2/files"), Some("files"));
        assert_eq!(project_tab("projects/2/terminal"), Some("terminal"));
        // The create-task form is the board underneath.
        assert_eq!(project_tab("projects/2/create-task"), Some(""));
        assert_eq!(create_task_project("projects/2/create-task"), Some(2));
        assert_eq!(create_task_project("projects/2"), None);
        assert_eq!(create_task_project("projects/x/create-task"), None);
        assert_eq!(create_task_project("projects/2/create-task/1"), None);
        assert_eq!(create_task_route(2), "projects/2/create-task");
        assert_eq!(project_tab("projects/2/"), None);
        assert_eq!(project_tab("projects/x"), None);
        assert_eq!(project_tab("inbox"), None);
        assert_eq!(project_tab_route(2, ""), "projects/2");
        assert_eq!(project_tab_route(2, "artifacts"), "projects/2/artifacts");
        // A tab sits on its project's nav row.
        assert_eq!(nav_id("projects/2/artifacts"), "nav-project-2");
        assert_eq!(nav_route("projects/2/artifacts"), "projects/2");
        assert_eq!(nav_route("kb"), "kb");
    }

    #[test]
    fn a_known_tab_of_an_existing_project_is_kept_and_an_unknown_one_is_not() {
        let projects = projects(&["Zero", "Alpha"]);
        let at = |r| effective(r, Some(&projects));
        assert_eq!(at("projects/2/artifacts"), "projects/2/artifacts");
        assert_eq!(at("projects/2/mystery"), "dashboard");
        assert_eq!(at("projects/9/artifacts"), "dashboard");
        assert_eq!(
            effective("projects/9/artifacts", None),
            "projects/9/artifacts"
        );
        assert_eq!(effective("projects/9/mystery", None), "dashboard");
        assert_eq!(
            title("projects/2/artifacts", &projects).as_deref(),
            Some("Alpha")
        );
    }

    #[test]
    fn settings_has_tabs_and_an_unknown_one_is_the_first() {
        assert_eq!(settings_tab("settings"), Some("hooks"));
        assert_eq!(settings_tab("settings/hooks"), Some("hooks"));
        assert_eq!(settings_tab("settings/keyboard"), Some("keyboard"));
        assert_eq!(settings_tab("settings/Pricing"), Some("pricing"));
        // Gestures is the old Mac app's camera: not a tab here.
        assert_eq!(settings_tab("settings/gestures"), Some("hooks"));
        assert_eq!(settings_tab("settings/mystery"), Some("hooks"));
        assert_eq!(settings_tab("settings/"), None);
        assert_eq!(settings_tab("settings/a/b"), None);
        assert_eq!(settings_tab("settingsx"), None);
        assert_eq!(settings_tab("inbox"), None);
        assert_eq!(settings_tab("projects/2/settings"), None);
        assert_eq!(settings_tab_route("hooks"), "settings");
        assert_eq!(settings_tab_route("memory"), "settings/memory");
        // Every tab sits on the one nav row.
        assert_eq!(nav_id("settings/memory"), "nav-settings");
        assert_eq!(nav_route("settings/memory"), "settings");
        assert_eq!(nav_id("settings"), "nav-settings");
        assert_eq!(nav_id("kb"), "nav-kb");
        let projects = projects(&["Zero"]);
        assert_eq!(
            effective("settings/memory", Some(&projects)),
            "settings/memory"
        );
        assert_eq!(effective("settings/a/b", Some(&projects)), "dashboard");
        assert_eq!(
            title("settings/pricing", &projects).as_deref(),
            Some("Settings")
        );
    }

    #[test]
    fn library_has_tabs_and_runs_and_an_unknown_tab_is_the_first() {
        let at = |tab, run| Some(LibraryRoute { tab, run });
        assert_eq!(library_route("library"), at("claude-code", None));
        assert_eq!(library_route("library/"), at("claude-code", None));
        assert_eq!(library_route("library/scripts"), at("scripts", None));
        assert_eq!(library_route("library/Workflows"), at("workflows", None));
        assert_eq!(library_route("library/mystery"), at("claude-code", None));
        assert_eq!(
            library_route("library/claude-code"),
            at("claude-code", None)
        );
        assert_eq!(
            library_route("library/scripts/runs/12"),
            at("scripts", Some(12))
        );
        assert_eq!(
            library_route("library/scripts/runs/12/"),
            at("scripts", Some(12))
        );
        // Not a run: the segment is not all digits, or is empty.
        assert_eq!(library_route("library/scripts/runs/x"), None);
        assert_eq!(library_route("library/scripts/runs/"), None);
        assert_eq!(library_route("library/a/b"), None);
        assert_eq!(library_route("libraryx"), None);
        assert_eq!(library_route("workflows"), None);
        assert_eq!(library_tab_route("claude-code"), "library");
        assert_eq!(library_tab_route("scripts"), "library/scripts");
        assert_eq!(library_run_route(7), "library/scripts/runs/7");
        // Every tab and a run sit on the one nav row.
        assert_eq!(nav_id("library/scripts/runs/7"), "nav-library");
        assert_eq!(nav_id("library/workflows"), "nav-library");
        assert_eq!(nav_id("workflows"), "nav-workflows");
        let projects = projects(&["Zero"]);
        assert_eq!(
            effective("library/scripts/runs/7", Some(&projects)),
            "library/scripts/runs/7"
        );
        assert_eq!(effective("library/a/b", Some(&projects)), "dashboard");
        assert_eq!(
            title("library/scripts", &projects).as_deref(),
            Some("Library")
        );
    }

    #[test]
    fn workflows_has_an_overview_lists_and_builders() {
        use WorkflowsAt::*;
        assert_eq!(workflows_route("workflows"), Some(Overview));
        assert_eq!(
            workflows_route("workflows/7"),
            Some(Builder {
                project: None,
                id: 7
            })
        );
        assert_eq!(workflows_route("projects/3/workflows"), Some(List(3)));
        assert_eq!(
            workflows_route("projects/3/workflows/7"),
            Some(Builder {
                project: Some(3),
                id: 7
            })
        );
        for bad in [
            "workflows/",
            "workflows/x",
            "workflows/7/8",
            "workflowsx",
            "projects/3",
            "projects/3/",
            "projects/3/workflows/",
            "projects/3/workflows/x",
            "projects/x/workflows",
            "projects/3/workflowsx",
            "projects/3/artifacts",
            "library/workflows",
        ] {
            assert_eq!(workflows_route(bad), None, "{bad}");
        }
        assert_eq!(workflow_route(None, 7), "workflows/7");
        assert_eq!(workflow_route(Some(3), 7), "projects/3/workflows/7");
        assert_eq!(workflows_list_route(None), "workflows");
        assert_eq!(workflows_list_route(Some(3)), "projects/3/workflows");
        // The project's tab covers its list and its builder; the global
        // builder sits on the global nav row.
        assert_eq!(project_tab("projects/3/workflows"), Some("workflows"));
        assert_eq!(project_tab("projects/3/workflows/7"), Some("workflows"));
        assert_eq!(project_tab("projects/3/workflows/x"), None);
        assert_eq!(nav_id("projects/3/workflows/7"), "nav-project-3");
        assert_eq!(nav_id("workflows/7"), "nav-workflows");
        let projects = projects(&["Zero"]);
        assert_eq!(effective("workflows/7", Some(&projects)), "workflows/7");
        assert_eq!(effective("workflows/x", Some(&projects)), "dashboard");
        assert_eq!(
            effective("projects/1/workflows/7", Some(&projects)),
            "projects/1/workflows/7"
        );
        assert_eq!(
            effective("projects/9/workflows", Some(&projects)),
            "dashboard"
        );
        assert_eq!(
            title("workflows/7", &projects).as_deref(),
            Some("Workflows")
        );
        assert_eq!(
            title("projects/1/workflows/7", &projects).as_deref(),
            Some("Zero")
        );
    }

    #[test]
    fn the_project_tabs_are_the_webs_pane_tabs_in_order() {
        // `PANE_TABS` in `frontend/src/projectPanes.ts`; the board is `""`.
        let tabs: Vec<_> = PROJECT_TABS.iter().map(|(t, _)| *t).collect();
        assert_eq!(
            tabs,
            [
                "dashboard",
                "",
                "workflows",
                "git",
                "files",
                "artifacts",
                "terminal",
                "settings"
            ]
        );
        // The web's nav puts Terminal right after Inbox.
        assert_eq!(GLOBALS[2].0, "terminal");
    }

    #[test]
    fn the_switcher_filters_by_case_insensitive_substring() {
        let projects = projects(&["Alpha", "beta", "Alphabet"]);
        let names = |q| -> Vec<_> { matching(&projects, q).iter().map(|p| p.id).collect() };
        assert_eq!(names(""), [1, 2, 3]);
        assert_eq!(names("ALPHA"), [1, 3]);
        assert_eq!(names("et"), [2, 3]);
        assert!(names("zzz").is_empty());
    }
}
