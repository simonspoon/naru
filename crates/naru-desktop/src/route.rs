//! The screens the nav can open (task 2893), named as the web UI's routes
//! are, and the project list the nav and the switcher show.

use naru::core::Project;

/// The global screens, in nav order: route, label.
pub const GLOBALS: [(&str, &str); 9] = [
    ("dashboard", "Dashboard"),
    ("inbox", "Inbox"),
    ("kb", "Knowledge base"),
    ("live", "Live"),
    ("ambient", "Ambient"),
    ("library", "Library"),
    ("workflows", "Workflows"),
    ("agent-watcher", "Agent watcher"),
    ("settings", "Settings"),
];

/// A project's tabs, in tab-row order: route suffix, label. The board is the
/// bare route (`projects/<id>`); every other tab is `projects/<id>/<tab>`.
pub const PROJECT_TABS: [(&str, &str); 3] = [
    ("", "Board"),
    ("artifacts", "Artifacts"),
    ("settings", "Settings"),
];

pub fn project_route(id: i64) -> String {
    format!("projects/{id}")
}

/// The route of tab `tab` of project `id`; `""` is the board.
pub fn project_tab_route(id: i64, tab: &str) -> String {
    if tab.is_empty() {
        project_route(id)
    } else {
        format!("projects/{id}/{tab}")
    }
}

/// The nav row a route belongs to: a project's tabs all sit on its row.
pub fn nav_route(route: &str) -> String {
    match project_id(route) {
        Some(id) => project_route(id),
        None => route.to_string(),
    }
}

/// The accessibility id of a route's nav row: `nav-<route>`, and
/// `nav-project-<id>` for a project.
pub fn nav_id(route: &str) -> String {
    match project_id(route) {
        Some(id) => format!("nav-project-{id}"),
        None => format!("nav-{route}"),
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
        (None, _) => GLOBALS.iter().any(|(r, _)| *r == saved),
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
    fn the_switcher_filters_by_case_insensitive_substring() {
        let projects = projects(&["Alpha", "beta", "Alphabet"]);
        let names = |q| -> Vec<_> { matching(&projects, q).iter().map(|p| p.id).collect() };
        assert_eq!(names(""), [1, 2, 3]);
        assert_eq!(names("ALPHA"), [1, 3]);
        assert_eq!(names("et"), [2, 3]);
        assert!(names("zzz").is_empty());
    }
}
