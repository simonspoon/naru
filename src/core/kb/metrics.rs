//! `naru kb metrics` (naru task 3048): the early-warning numbers of the
//! claims plan, one JSON object, appended by every cleanup run to
//! `<kb>/metrics.jsonl`. See docs/kb.md.

use super::*;
use std::collections::HashMap;

/// The numbers of the kb at `root` now. `conflicts` is the run's
/// `conflicts.txt` (its lines are `contradicts_open`) and `fixture` the
/// `contradicts=` of a `scripts/kb-conflict-fixture.sh` run; each is `null`
/// when not given.
pub fn metrics(root: &Path, conflicts: Option<&Path>, fixture: Option<u64>) -> Result<Value> {
    let (mut notes, mut claims, mut migrated, mut unresolved) = (0u64, 0u64, 0u64, 0u64);
    // Claims per entity (the part of an `about` before `#`).
    let mut per_entity: HashMap<String, u64> = HashMap::new();
    for (_, _, p) in parsed_notes(root)? {
        notes += 1;
        let metas: Vec<ClaimMeta> = parse_claims(&p.body)
            .into_iter()
            .filter_map(|c| c.meta)
            .collect();
        if metas.is_empty() {
            // An old free-body note is one claim with no about.
            claims += 1;
            unresolved += 1;
            continue;
        }
        migrated += 1;
        for m in metas {
            claims += 1;
            let entity = m.about.as_deref().map(|a| a.split('#').next().unwrap_or(a));
            match entity {
                None | Some("") | Some(UNRESOLVED) => unresolved += 1,
                Some(e) => *per_entity.entry(e.to_string()).or_default() += 1,
            }
        }
    }
    let entities = vocab_list(root)?;
    let ratio = |n: u64, d: u64| (d > 0).then(|| n as f64 / d as f64);
    let single = per_entity.values().filter(|n| **n == 1).count() as u64;
    let contradicts_open = match conflicts {
        Some(f) => Some(
            fs::read_to_string(f)
                .map_err(|e| Error::Validation(format!("cannot read {}: {e}", f.display())))?
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count(),
        ),
        None => None,
    };
    Ok(json!({
        "at": now_iso(),
        "notes": notes,
        "claims": claims,
        "migrated_notes": migrated,
        "unmigrated_notes": notes - migrated,
        "entities": entities.len(),
        "aliases": alias_rows(root, &entities)?.len(),
        "single_use_entity_ratio": ratio(single, per_entity.len() as u64),
        "unresolved_claim_rate": ratio(unresolved, claims),
        "contradicts_open": contradicts_open,
        "fixture_contradicts": fixture,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(root: &Path, topic: &str, slug: &str, id: &str, body: &str) {
        fs::create_dir_all(root.join("topics").join(topic)).unwrap();
        let text = render(id, slug, &[], &[], &[], "2026-10-01T00:00:00Z", body);
        fs::write(root.join(format!("topics/{topic}/{slug}.md")), text).unwrap();
    }

    #[test]
    fn every_field_matches_a_hand_counted_kb() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("kb");
        let cur = "status: current; kind: fact";
        // 5 notes: 3 migrated, 2 free-body.
        note(
            &root,
            "t",
            "a",
            "11111111-1111-4111-8111-111111111111",
            &format!(
                "A free paragraph is prose, not a claim.\n\n- One.\n  {{about: alpha#x; {cur}}} ^c-a00001\n\n- Two.\n  {{about: alpha#y; {cur}}} ^c-a00002\n\n- Three.\n  {{about: beta#x; {cur}}} ^c-a00003"
            ),
        );
        note(
            &root,
            "t",
            "b",
            "22222222-2222-4222-8222-222222222222",
            &format!(
                "- Four.\n  {{about: gamma#x; status: superseded; kind: fact}} ^c-b00001\n\n- Five.\n  {{about: unresolved#w; {cur}}} ^c-b00002\n\n- Six.\n  {{about: unresolved#z; {cur}}} ^c-b00003"
            ),
        );
        note(
            &root,
            "u",
            "c",
            "33333333-3333-4333-8333-333333333333",
            &format!(
                "- Seven.\n  {{{cur}}} ^c-c00001\n\n- Eight.\n  {{about: alpha#z; {cur}}} ^c-c00002"
            ),
        );
        note(
            &root,
            "u",
            "d",
            "44444444-4444-4444-8444-444444444444",
            "Free body one.",
        );
        note(
            &root,
            "u",
            "e",
            "55555555-5555-4555-8555-555555555555",
            "Free body two.\n\nMore.",
        );
        // 4 entities in the vocabulary (delta has no claim).
        for e in ["alpha", "beta", "gamma", "delta"] {
            let entity = Entity {
                id: e.into(),
                kind: "component".into(),
                name: e.into(),
                desc: String::new(),
                artifact: String::new(),
                aliases: Vec::new(),
                origin: "test".into(),
                state: "active".into(),
                since: "2026-10-01".into(),
            };
            append_entity(&root, &entity).unwrap();
        }
        let conflicts = d.path().join("conflicts.txt");
        fs::write(&conflicts, "CONFLICT: a ^c-1 ^c-2 - x\n\nCONFLICT: b - y\n").unwrap();

        let m = metrics(&root, Some(&conflicts), Some(3)).unwrap();
        // claims: 3 + 3 + 2 lines, plus 1 per free-body note = 10.
        // unresolved: unresolved#w, unresolved#z, no about, 2 free-body = 5.
        // entities with claims: alpha 3, beta 1, gamma 1 -> 2 of 3 single-use.
        let want = json!({
            "notes": 5, "claims": 10, "migrated_notes": 3, "unmigrated_notes": 2,
            "entities": 4, "single_use_entity_ratio": 2.0 / 3.0,
            "unresolved_claim_rate": 0.5, "contradicts_open": 2, "fixture_contradicts": 3,
        });
        for (k, v) in want.as_object().unwrap() {
            assert_eq!(&m[k], v, "{k}: {m}");
        }
        assert!(m["at"].is_string(), "{m}");

        // Not given, and an empty kb: null, never a division by zero.
        let empty = d.path().join("none");
        let m = metrics(&empty, None, None).unwrap();
        assert_eq!(m["notes"], 0);
        assert!(m["single_use_entity_ratio"].is_null(), "{m}");
        assert!(m["unresolved_claim_rate"].is_null(), "{m}");
        assert!(m["contradicts_open"].is_null() && m["fixture_contradicts"].is_null());
    }
}
