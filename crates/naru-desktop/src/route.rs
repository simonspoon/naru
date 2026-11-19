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

pub fn project_route(id: i64) -> String {
    format!("projects/{id}")
}

/// The accessibility id of a route's nav row: `nav-<route>`, and
/// `nav-project-<id>` for a project.
pub fn nav_id(route: &str) -> String {
    match project_id(route) {
        Some(id) => format!("nav-project-{id}"),
        None => format!("nav-{route}"),
    }
}

/// The id in a `projects/<id>` route.
pub fn project_id(route: &str) -> Option<i64> {
    route.strip_prefix("projects/")?.parse().ok()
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
    fn the_switcher_filters_by_case_insensitive_substring() {
        let projects = projects(&["Alpha", "beta", "Alphabet"]);
        let names = |q| -> Vec<_> { matching(&projects, q).iter().map(|p| p.id).collect() };
        assert_eq!(names(""), [1, 2, 3]);
        assert_eq!(names("ALPHA"), [1, 3]);
        assert_eq!(names("et"), [2, 3]);
        assert!(names("zzz").is_empty());
    }
}
