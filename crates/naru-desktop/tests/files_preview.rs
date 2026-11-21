//! The Files tab's previews (task 2926): `preview.rs`' pure rules, one test per
//! case of the web's `fileCsv.test.ts`, `fileHtml.test.ts`, `fileImage.test.ts`,
//! `fileMedia.test.ts`, `markdownAssets.test.ts`, `imageZoom.test.ts` and the
//! `previewsAt` case of `fileLimit.test.ts` (same assertions), plus checks of
//! `split_frontmatter`, `html_page` and `navigation_allowed`, then headless
//! (GPUI TestPlatform) checks of the host.
//!
//! Skipped web cases: imageZoom's `pinchView` cases (three) and `zoomKeyAction`
//! cases ("maps + - 0 1", "leaves modified keys to the browser"), which the
//! Rust port has no counterpart for; `wheelZoomFactor`'s line-delta assertion
//! (`wheelZoomFactor(1, 1)`), since `wheel_zoom_factor` takes a pixel delta
//! only. The "steps and formats" case keeps its `stepScale` and `zoomPercent`
//! assertions.

mod common;

use naru_desktop::files::preview::{
    Extent, MAX_ZOOM, MIN_ZOOM, MediaKind, PREVIEW_MAX_CHARS, Point, Table, ZoomView, clamp_view,
    delimiter_for, encode_component, fit_scale, fit_view, html_page, image_mime_for_path, is_fit,
    is_html_document_path, is_image_path, media_for_path, media_origin, media_page, media_url,
    navigation_allowed, pan_by, parse_delimited, previews_at, resolve_markdown_image_src,
    resolve_view, scale_bounds, split_frontmatter, step_scale, wheel_zoom_factor, zoom_at,
    zoom_percent,
};

// fileCsv.test.ts ----------------------------------------------------------

fn rows(t: &Option<Table>) -> Vec<Vec<String>> {
    t.as_ref().expect("a table").rows.clone()
}

fn v(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|s| s.to_string()).collect()
}

#[test]
fn delimiter_for_maps_the_two_tabular_tags_and_nothing_else() {
    assert_eq!(delimiter_for(Some("csv")), Some(','));
    assert_eq!(delimiter_for(Some("tsv")), Some('\t'));
    assert_eq!(delimiter_for(Some("markdown")), None);
    assert_eq!(delimiter_for(None), None);
}

#[test]
fn parse_splits_plain_records_into_a_header_and_rows() {
    let t = parse_delimited("a,b\n1,2\n3,4\n", ',', 1000);
    assert_eq!(
        t,
        Some(Table {
            header: v(&["a", "b"]),
            rows: vec![v(&["1", "2"]), v(&["3", "4"])],
            total: 2,
            truncated: false,
        })
    );
}

#[test]
fn parse_keeps_a_delimiter_inside_a_quoted_field_in_one_cell() {
    let t = parse_delimited("a,b\n\"x,y\",2\n", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["x,y", "2"])]);
}

#[test]
fn parse_keeps_a_newline_inside_a_quoted_field_in_one_cell() {
    let t = parse_delimited("a,b\n\"line1\nline2\",2\n", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["line1\nline2", "2"])]);
    assert_eq!(t.unwrap().total, 1);
}

#[test]
fn parse_reads_a_doubled_quote_as_one_literal_quote() {
    let t = parse_delimited("a,b\n\"say \"\"hi\"\"\",2\n", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["say \"hi\"", "2"])]);
}

#[test]
fn parse_ends_a_record_on_crlf_as_well_as_lf() {
    let t = parse_delimited("a,b\r\n1,2\r\n", ',', 1000);
    assert_eq!(t.as_ref().unwrap().header, v(&["a", "b"]));
    assert_eq!(rows(&t), vec![v(&["1", "2"])]);
}

#[test]
fn parse_does_not_turn_a_trailing_newline_into_a_phantom_empty_row() {
    assert_eq!(parse_delimited("a,b\n1,2\n", ',', 1000).unwrap().total, 1);
    assert_eq!(parse_delimited("a,b\n1,2", ',', 1000).unwrap().total, 1);
}

#[test]
fn parse_keeps_ragged_rows_exactly_as_parsed() {
    let t = parse_delimited("a,b,c\n1\n1,2,3,4\n", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["1"]), v(&["1", "2", "3", "4"])]);
}

#[test]
fn parse_treats_a_quote_that_is_not_at_the_start_of_a_field_as_a_literal() {
    // One stray inch mark must not swallow the rest of the file into one cell.
    let t = parse_delimited("a,b\nhe said \"hi\nbob,2\n", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["he said \"hi"]), v(&["bob", "2"])]);
    assert_eq!(t.unwrap().total, 2);
}

#[test]
fn parse_keeps_literal_quotes_inside_an_unquoted_field() {
    let t = parse_delimited("a,b\nHe said \"hi\" today,2\n", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["He said \"hi\" today", "2"])]);
}

#[test]
fn parse_ends_a_quoted_field_left_open_at_eof_with_what_it_had() {
    let t = parse_delimited("a,b\n\"x,y", ',', 1000);
    assert_eq!(rows(&t), vec![v(&["x,y"])]);
    assert_eq!(t.unwrap().total, 1);
}

#[test]
fn parse_is_none_for_empty_input() {
    assert_eq!(parse_delimited("", ',', 1000), None);
}

#[test]
fn parse_is_none_when_the_first_record_is_a_single_empty_field() {
    assert_eq!(parse_delimited("\na,b\n1,2\n", ',', 1000), None);
    assert_eq!(parse_delimited("\n", ',', 1000), None);
}

#[test]
fn parse_is_a_table_with_no_body_rows_for_a_header_only_file() {
    assert_eq!(
        parse_delimited("a,b,c\n", ',', 1000),
        Some(Table {
            header: v(&["a", "b", "c"]),
            rows: vec![],
            total: 0,
            truncated: false,
        })
    );
}

#[test]
fn parse_caps_rendered_rows_at_max_rows_while_counting_the_whole_file() {
    let mut text = String::from("a\n");
    for i in 0..50 {
        text.push_str(&format!("{i}\n"));
    }
    let t = parse_delimited(&text, ',', 10).unwrap();
    assert_eq!(t.rows.len(), 10);
    assert_eq!(t.rows[9], v(&["9"]));
    assert_eq!(t.total, 50);
    assert!(t.truncated);
}

#[test]
fn parse_parses_tab_delimited_text() {
    let t = parse_delimited("a\tb\n1\t2\n", '\t', 1000);
    assert_eq!(t.as_ref().unwrap().header, v(&["a", "b"]));
    assert_eq!(rows(&t), vec![v(&["1", "2"])]);
}

// fileHtml.test.ts ---------------------------------------------------------

#[test]
fn html_accepts_both_document_extensions() {
    assert!(is_html_document_path("index.html"));
    assert!(is_html_document_path("docs/old.htm"));
}

#[test]
fn html_is_case_insensitive_on_the_extension() {
    assert!(is_html_document_path("INDEX.HTML"));
    assert!(is_html_document_path("a/Page.HtM"));
}

#[test]
fn html_rejects_the_other_sources_the_server_also_calls_html() {
    assert!(!is_html_document_path("src/App.vue"));
    assert!(!is_html_document_path("src/App.svelte"));
    assert!(!is_html_document_path("src/App.astro"));
}

#[test]
fn html_reads_the_final_extension_only() {
    assert!(!is_html_document_path("index.html.txt"));
    assert!(is_html_document_path("notes.txt.html"));
}

#[test]
fn html_rejects_a_name_with_no_extension_of_its_own() {
    assert!(!is_html_document_path("README"));
    assert!(!is_html_document_path(".html"));
    assert!(!is_html_document_path("a/.htm"));
    assert!(!is_html_document_path(""));
}

#[test]
fn html_rejects_a_directory_component_that_looks_like_one() {
    assert!(!is_html_document_path("site.html/index.md"));
}

// fileImage.test.ts --------------------------------------------------------

#[test]
fn image_maps_every_allowlisted_extension_to_its_mime_type() {
    assert_eq!(image_mime_for_path("a.png"), Some("image/png"));
    assert_eq!(image_mime_for_path("a.jpg"), Some("image/jpeg"));
    assert_eq!(image_mime_for_path("a.jpeg"), Some("image/jpeg"));
    assert_eq!(image_mime_for_path("a.gif"), Some("image/gif"));
    assert_eq!(image_mime_for_path("a.webp"), Some("image/webp"));
    assert_eq!(image_mime_for_path("a.bmp"), Some("image/bmp"));
    assert_eq!(image_mime_for_path("a.ico"), Some("image/x-icon"));
    assert_eq!(image_mime_for_path("a.svg"), Some("image/svg+xml"));
}

#[test]
fn image_is_case_insensitive_on_the_extension() {
    assert_eq!(image_mime_for_path("A.PNG"), Some("image/png"));
    assert_eq!(image_mime_for_path("logo.JpEg"), Some("image/jpeg"));
    assert_eq!(image_mime_for_path("docs/Icon.ICO"), Some("image/x-icon"));
}

#[test]
fn image_reads_the_final_extension_only() {
    assert_eq!(image_mime_for_path("foo.png.html"), None);
    assert_eq!(image_mime_for_path("foo.html.png"), Some("image/png"));
}

#[test]
fn image_rejects_text_file_types() {
    for p in ["a.html", "a.htm", "a.md", "a.rs", "a.json"] {
        assert_eq!(image_mime_for_path(p), None, "{p}");
    }
}

#[test]
fn image_rejects_a_path_with_no_extension() {
    assert_eq!(image_mime_for_path("README"), None);
    assert_eq!(image_mime_for_path("src/core/store"), None);
    assert_eq!(image_mime_for_path(""), None);
}

#[test]
fn image_rejects_a_dotfile_whose_leading_dot_is_not_an_extension_marker() {
    assert_eq!(image_mime_for_path(".gitignore"), None);
    assert_eq!(image_mime_for_path("cfg/.env"), None);
    assert_eq!(image_mime_for_path(".png"), None);
}

#[test]
fn image_ignores_dots_in_parent_directories() {
    assert_eq!(image_mime_for_path("a.png/README"), None);
    assert_eq!(image_mime_for_path("v1.2/logo.png"), Some("image/png"));
}

#[test]
fn is_image_path_is_the_boolean_face_of_image_mime_for_path() {
    assert!(is_image_path("docs/logo.svg"));
    assert!(!is_image_path("docs/notes.md"));
    assert!(!is_image_path(".gitignore"));
}

// fileMedia.test.ts --------------------------------------------------------

fn media_kind(p: &str) -> Option<MediaKind> {
    media_for_path(p).map(|(k, _)| k)
}

#[test]
fn media_classifies_video_and_audio_extensions() {
    for n in ["a.mp4", "a.mov", "a.m4v", "a.webm"] {
        assert_eq!(media_kind(n), Some(MediaKind::Video), "{n}");
    }
    for n in [
        "a.m4a", "a.mp3", "a.wav", "a.ogg", "a.oga", "a.aac", "a.flac",
    ] {
        assert_eq!(media_kind(n), Some(MediaKind::Audio), "{n}");
    }
}

#[test]
fn media_maps_mime_types_like_the_server() {
    assert_eq!(
        media_for_path("x/clip.mov").map(|m| m.1),
        Some("video/quicktime")
    );
    assert_eq!(media_for_path("a.m4a").map(|m| m.1), Some("audio/mp4"));
    assert_eq!(media_for_path("a.m4v").map(|m| m.1), Some("video/mp4"));
    assert_eq!(media_for_path("a.oga").map(|m| m.1), Some("audio/ogg"));
}

#[test]
fn media_is_case_insensitive_and_judges_the_last_extension_only() {
    assert!(media_for_path("DIR/Song.MP3").is_some());
    assert!(media_for_path("clip.mp4.html").is_none());
}

#[test]
fn media_refuses_non_media_extensionless_and_dotfile_names() {
    for n in ["a.png", "a.mkv", "noext", ".mp4", "dir.mp4/file", "a.txt"] {
        assert!(media_for_path(n).is_none(), "{n}");
    }
}

// markdownAssets.test.ts ---------------------------------------------------

fn md(dir: &str, src: &str) -> Option<String> {
    resolve_markdown_image_src(dir, src)
}

fn s(x: &str) -> Option<String> {
    Some(x.to_string())
}

#[test]
fn md_resolves_a_relative_src_against_the_markdown_file_directory() {
    assert_eq!(md("", "./a.png"), s("a.png"));
    assert_eq!(md("", "a.png"), s("a.png"));
    assert_eq!(md("docs", "imgs/b.svg"), s("docs/imgs/b.svg"));
    assert_eq!(md("docs", "./imgs/b.svg"), s("docs/imgs/b.svg"));
}

#[test]
fn md_walks_up_with_dot_dot() {
    assert_eq!(md("docs/sub", "../c.png"), s("docs/c.png"));
    assert_eq!(md("docs/sub", "../../c.png"), s("c.png"));
    assert_eq!(md("docs/sub", "../imgs/./c.png"), s("docs/imgs/c.png"));
}

#[test]
fn md_refuses_a_dot_dot_chain_that_escapes_the_repo_root() {
    assert_eq!(md("docs", "../../../etc/passwd"), None);
    assert_eq!(md("", "../a.png"), None);
    assert_eq!(md("docs", "/../a.png"), None);
}

#[test]
fn md_treats_a_leading_slash_as_repo_root_relative() {
    assert_eq!(md("docs/sub", "/logo.png"), s("logo.png"));
    assert_eq!(md("", "/logo.png"), s("logo.png"));
    assert_eq!(md("docs", "/imgs/logo.png"), s("imgs/logo.png"));
}

#[test]
fn md_refuses_anything_with_an_absolute_url_scheme() {
    assert_eq!(md("docs", "https://x/y.png"), None);
    assert_eq!(md("docs", "http://x/y.png"), None);
    assert_eq!(md("docs", "data:image/png;base64,AAA"), None);
    assert_eq!(md("docs", "mailto:someone@example.com"), None);
    assert_eq!(md("docs", "weird-scheme:y.png"), None);
}

#[test]
fn md_refuses_a_protocol_relative_url() {
    assert_eq!(md("docs", "//cdn/x.png"), None);
}

#[test]
fn md_refuses_an_anchor_and_an_empty_src() {
    assert_eq!(md("docs", "#anchor"), None);
    assert_eq!(md("docs", ""), None);
    assert_eq!(md("docs", "   "), None);
}

#[test]
fn md_strips_a_query_or_fragment_before_resolving() {
    assert_eq!(md("", "a.png?v=2"), s("a.png"));
    assert_eq!(md("", "a.png#x"), s("a.png"));
    assert_eq!(md("docs", "imgs/b.svg?w=10#frag"), s("docs/imgs/b.svg"));
}

#[test]
fn md_decodes_percent_escapes_into_the_real_filename() {
    assert_eq!(md("docs", "my%20logo.png"), s("docs/my logo.png"));
    assert_eq!(md("", "./a%2Bb.png"), s("a+b.png"));
    assert_eq!(md("", "a%23b.png"), s("a#b.png"));
}

#[test]
fn md_refuses_a_separator_or_dot_segment_smuggled_in_behind_an_escape() {
    assert_eq!(md("docs", "a%2Fb.png"), None);
    assert_eq!(md("docs", "%2E%2E/x.png"), None);
    assert_eq!(md("docs", "%2e/x.png"), None);
}

#[test]
fn md_keeps_a_malformed_escape_verbatim() {
    assert_eq!(md("", "100%.png"), s("100%.png"));
}

#[test]
fn md_treats_a_backslash_as_an_ordinary_character_not_a_separator() {
    assert_eq!(md("docs", "a\\b.png"), s("docs/a\\b.png"));
}

#[test]
fn md_refuses_a_src_that_normalises_away_to_nothing() {
    assert_eq!(md("", "."), None);
    assert_eq!(md("", "/"), None);
    assert_eq!(md("docs", "../"), None);
}

// imageZoom.test.ts --------------------------------------------------------

const STAGE: Extent = Extent { w: 800., h: 600. };
const BIG: Extent = Extent { w: 4000., h: 2000. };
const TINY: Extent = Extent { w: 16., h: 16. };

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3, "{a} != {b}");
}

fn near_view(a: ZoomView, b: ZoomView) {
    near(a.scale, b.scale);
    near(a.x, b.x);
    near(a.y, b.y);
}

fn zv(scale: f32, x: f32, y: f32) -> ZoomView {
    ZoomView { scale, x, y }
}

/// Where the image pixel `p` (image coordinates) sits on the stage.
fn on_stage(v: ZoomView, p: Point) -> Point {
    Point {
        x: v.x + p.x * v.scale,
        y: v.y + p.y * v.scale,
    }
}

#[test]
fn fit_scale_shrinks_a_large_image_to_the_stage_on_its_tighter_axis() {
    near(fit_scale(BIG, STAGE), 0.2);
    near(fit_scale(Extent { w: 1000., h: 3000. }, STAGE), 0.2);
}

#[test]
fn fit_scale_never_upscales_a_small_image_past_100_percent() {
    near(fit_scale(TINY, STAGE), 1.);
    near(fit_scale(Extent { w: 800., h: 600. }, STAGE), 1.);
}

#[test]
fn fit_scale_answers_1_for_an_unknown_or_empty_size() {
    let zero = Extent { w: 0., h: 0. };
    near(fit_scale(zero, STAGE), 1.);
    near(fit_scale(BIG, zero), 1.);
}

#[test]
fn fit_view_centres_the_fitted_image() {
    near_view(fit_view(BIG, STAGE), zv(0.2, 0., 100.));
    near_view(fit_view(TINY, STAGE), zv(1., 392., 292.));
}

#[test]
fn resolve_view_none_is_the_fit_recomputed_for_the_current_stage() {
    near_view(resolve_view(None, BIG, STAGE), fit_view(BIG, STAGE));
    near(
        resolve_view(None, BIG, Extent { w: 400., h: 600. }).scale,
        0.1,
    );
}

#[test]
fn zoom_at_keeps_the_image_point_under_the_pointer_fixed() {
    let start = zv(1., -1000., -500.);
    let at = Point { x: 300., y: 250. };
    let img_point = Point {
        x: (at.x - start.x) / start.scale,
        y: (at.y - start.y) / start.scale,
    };
    for scale in [1.5, 2., 4., 0.5] {
        let r = zoom_at(start, scale, at, BIG, STAGE);
        near(r.scale, scale);
        let p = on_stage(r, img_point);
        near(p.x, at.x);
        near(p.y, at.y);
    }
}

#[test]
fn zoom_at_clamps_at_the_maximum_zoom() {
    let c = Point { x: 400., y: 300. };
    let r = zoom_at(fit_view(TINY, STAGE), 1000., c, TINY, STAGE);
    near(r.scale, MAX_ZOOM);
    near(zoom_at(r, r.scale * 2., c, TINY, STAGE).scale, MAX_ZOOM);
}

#[test]
fn zoom_at_clamps_at_the_minimum_zoom() {
    let c = Point { x: 400., y: 300. };
    let r = zoom_at(fit_view(TINY, STAGE), 0.0001, c, TINY, STAGE);
    near(r.scale, MIN_ZOOM);
}

#[test]
fn zoom_at_lets_a_huge_image_go_down_to_its_fit_below_min_zoom() {
    let huge = Extent { w: 40000., h: 100. };
    near(scale_bounds(huge, STAGE).0, 0.02);
    let o = Point { x: 0., y: 0. };
    near(zoom_at(zv(1., 0., 0.), 0., o, huge, STAGE).scale, 0.02);
}

#[test]
fn pan_keeps_a_zoomed_image_covering_the_stage() {
    let start = zv(1., -1000., -500.);
    near_view(pan_by(start, 1e6, 1e6, BIG, STAGE), zv(1., 0., 0.));
    near_view(
        pan_by(start, -1e6, -1e6, BIG, STAGE),
        zv(1., -3200., -1400.),
    );
    near_view(pan_by(start, 10., -20., BIG, STAGE), zv(1., -990., -520.));
}

#[test]
fn pan_centres_an_axis_on_which_the_image_is_smaller_than_the_stage() {
    // 4000x2000 at 0.25 is 1000x500: wider than the stage, shorter than it.
    let r = pan_by(zv(0.25, -100., 0.), 0., 400., BIG, STAGE);
    near(r.y, 50.);
    near(r.x, -100.);
}

#[test]
fn pan_re_bounds_a_stored_view_when_the_stage_changes_under_it() {
    let r = clamp_view(zv(1., -3200., -1400.), BIG, Extent { w: 2000., h: 600. });
    near(r.x, -2000.);
}

#[test]
fn wheel_zoom_factor_zooms_in_on_a_negative_delta_and_out_on_a_positive_one() {
    assert!(wheel_zoom_factor(-10.) > 1.);
    assert!(wheel_zoom_factor(10.) < 1.);
    near(wheel_zoom_factor(0.), 1.);
}

#[test]
fn wheel_zoom_factor_is_symmetric() {
    assert!((wheel_zoom_factor(-30.) * wheel_zoom_factor(30.) - 1.).abs() < 1e-6);
}

#[test]
fn wheel_zoom_factor_caps_one_coarse_notch() {
    assert_eq!(wheel_zoom_factor(1e6), wheel_zoom_factor(25.));
    assert!((wheel_zoom_factor(-100.) - 0.25f32.exp()).abs() < 1e-6);
}

#[test]
fn steps_and_formats() {
    assert!((step_scale(step_scale(1., true), false) - 1.).abs() < 1e-6);
    assert_eq!(zoom_percent(0.2), "20%");
    assert_eq!(zoom_percent(1.234), "123%");
}

#[test]
fn is_fit_recognises_the_fitted_view() {
    assert!(is_fit(fit_view(BIG, STAGE), BIG, STAGE));
    assert!(!is_fit(zv(1., 0., 0.), BIG, STAGE));
}

// fileLimit.test.ts --------------------------------------------------------

#[test]
fn previews_at_renders_markdown_up_to_the_threshold_and_not_past_it() {
    assert!(previews_at(0));
    assert!(previews_at(PREVIEW_MAX_CHARS));
    assert!(!previews_at(PREVIEW_MAX_CHARS + 1));
}

// split_frontmatter --------------------------------------------------------

#[test]
fn frontmatter_splits_a_leading_block() {
    let (fm, body) = split_frontmatter("---\ntitle: x\n---\n# Hi\n");
    assert_eq!(fm, Some("title: x"));
    assert_eq!(body, "# Hi\n");
}

#[test]
fn frontmatter_accepts_a_dot_dot_dot_closer() {
    let (fm, body) = split_frontmatter("---\na: 1\n...\nbody");
    assert_eq!(fm, Some("a: 1"));
    assert_eq!(body, "body");
}

#[test]
fn frontmatter_accepts_crlf() {
    let (fm, body) = split_frontmatter("---\r\na: 1\r\n---\r\nbody");
    assert_eq!(fm, Some("a: 1"));
    assert_eq!(body, "body");
}

#[test]
fn frontmatter_closer_may_end_the_file_without_a_newline() {
    let (fm, body) = split_frontmatter("---\na: 1\n---");
    assert_eq!(fm, Some("a: 1"));
    assert_eq!(body, "");
}

#[test]
fn frontmatter_not_on_line_one_is_not_frontmatter() {
    let text = "intro\n---\na: 1\n---\nbody";
    assert_eq!(split_frontmatter(text), (None, text));
    let text = "\n---\na: 1\n---\nbody";
    assert_eq!(split_frontmatter(text), (None, text));
}

#[test]
fn frontmatter_without_a_closer_is_none() {
    let text = "---\na: 1\nbody\n";
    assert_eq!(split_frontmatter(text), (None, text));
}

// html_page / navigation_allowed -------------------------------------------

#[test]
fn html_page_escapes_the_content_inside_srcdoc() {
    let page = html_page("<a href=\"x\">&</a>");
    assert!(page.contains("srcdoc=\"&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;\""));
    assert!(!page.contains("<a href"));
}

#[test]
fn html_page_has_an_empty_sandbox_and_a_csp() {
    let page = html_page("hi");
    assert!(page.contains("<iframe sandbox=\"\""));
    assert!(page.contains("http-equiv=\"Content-Security-Policy\""));
    assert!(page.contains("default-src 'none'"));
}

#[test]
fn navigation_is_allowed_only_to_about_blank_and_about_srcdoc() {
    assert!(navigation_allowed("", "about:blank"));
    assert!(navigation_allowed("", "about:srcdoc"));
    assert!(!navigation_allowed("", "https://example.com/"));
    assert!(!navigation_allowed("", "file:///etc/passwd"));
    assert!(!navigation_allowed("", "about:blank#x"));
    assert!(!navigation_allowed("", "javascript:alert(1)"));
}

// The player page (task 2967) ----------------------------------------------

#[test]
fn encode_component_matches_encode_uri_component() {
    assert_eq!(encode_component("a b/c&d.mp4"), "a%20b%2Fc%26d.mp4");
    assert_eq!(encode_component("é"), "%C3%A9");
    assert_eq!(encode_component("A-z_0.!~*'()"), "A-z_0.!~*'()");
}

#[test]
fn the_media_url_is_serves_raw_route_with_the_path_encoded() {
    assert_eq!(
        media_url("http://127.0.0.1:7771/", 4, "clips/my clip.mp4"),
        "http://127.0.0.1:7771/api/projects/4/files/raw?path=clips%2Fmy%20clip.mp4"
    );
}

#[test]
fn only_a_plain_http_origin_goes_into_the_policy() {
    assert_eq!(
        media_origin("http://127.0.0.1:7771/").as_deref(),
        Some("http://127.0.0.1:7771")
    );
    assert!(media_origin("https://serve.local").is_some());
    for bad in [
        "",
        "ftp://x",
        "http://",
        "http://a;b",
        "http://a b",
        "http://a/'x",
        "http://a/path",
    ] {
        assert!(media_origin(bad).is_none(), "{bad}");
    }
}

#[test]
fn the_player_page_has_the_right_element_a_media_only_policy_and_the_fallback() {
    let page = media_page(
        MediaKind::Video,
        "http://127.0.0.1:7771",
        4,
        "a&b.mp4",
        "n0nce",
    )
    .unwrap();
    assert!(page.contains("<video id=\"m\" src=\"http://127.0.0.1:7771/api/projects/4/files/raw?path=a%26b.mp4\" controls preload=\"metadata\">"));
    assert!(!page.contains("autoplay"));
    assert!(page.contains("default-src 'none'; media-src http://127.0.0.1:7771;"));
    assert!(page.contains("script-src 'nonce-n0nce'"));
    assert!(page.contains("<script nonce=\"n0nce\">"));
    assert!(page.contains("This app cannot play this file."));
    let audio = media_page(MediaKind::Audio, "http://127.0.0.1:7771", 4, "s.mp3", "n").unwrap();
    assert!(audio.contains("<audio id=\"m\""));
    assert!(media_page(MediaKind::Audio, "http://a;b", 4, "s.mp3", "n").is_none());
}

// Headless checks follow.

mod headless {
    use gpui::{
        AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
        WindowHandle,
    };
    use gpui_component::Root;
    use naru::core::Store;
    use naru_desktop::Main;
    use naru_desktop::data::Data;
    use naru_desktop::files::preview::{Kind, MediaKind};
    use naru_desktop::layout::Layout;
    use naru_desktop::whiteboard::{Surface, SurfaceFactory};
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    /// A 4 × 3 PNG.
    const PNG: [u8; 75] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 3, 8, 6,
        0, 0, 0, 180, 244, 174, 198, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 56, 161, 161, 241,
        31, 25, 51, 16, 20, 0, 0, 123, 241, 25, 21, 26, 134, 115, 137, 0, 0, 0, 0, 73, 69, 78, 68,
        174, 66, 96, 130,
    ];

    struct Shell {
        window: WindowHandle<Root>,
        main: Entity<Main>,
    }

    fn fixture(root: &Path) {
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(
            root.join("README.md"),
            "---\ntitle: Fixture\n---\n# PREVIEW-HEADING\n\nSome *prose*.\n",
        )
        .unwrap();
        std::fs::write(root.join("logo.png"), PNG).unwrap();
        std::fs::write(root.join("broken.png"), b"not a png").unwrap();
        std::fs::write(root.join("data.csv"), "a,b\n1,2\n3,\"x,y\"\n5,6\n").unwrap();
        std::fs::write(
            root.join("page.html"),
            "<!doctype html><h1>HTML-MARKER</h1>",
        )
        .unwrap();
        std::fs::write(root.join("clip.mp4"), [0u8, 0, 0, 24, 102, 116]).unwrap();
        std::fs::write(root.join("song.mp3"), [0u8, 0, 0, 24, 102, 116]).unwrap();
        std::fs::write(root.join("notes.txt"), "plain\n").unwrap();
    }

    /// A web view that records the pages it is given.
    struct Recorder(Rc<RefCell<Vec<String>>>);

    impl Surface for Recorder {
        fn load(&mut self, _: &str, _: &mut gpui::App) -> Result<(), String> {
            Ok(())
        }
        fn load_html(&mut self, html: &str, _: &mut gpui::App) -> Result<(), String> {
            self.0.borrow_mut().push(html.to_string());
            Ok(())
        }
        fn set_visible(&mut self, _: bool, _: &mut gpui::App) {}
        fn element(&self) -> Option<gpui::AnyElement> {
            None
        }
    }

    fn open(cx: &mut TestAppContext) -> (Shell, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
        fixture(&folder);
        let mut store = Store::open(&db).unwrap();
        store
            .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
            .unwrap();
        cx.executor().allow_parking();
        let layout = tmp.path().join("layout.json");
        Layout {
            screen: "projects/1".into(),
            ..Layout::default()
        }
        .save(&layout)
        .unwrap();
        let (window, main) = cx.update(|cx| {
            gpui_component::init(cx);
            crate::common::open_main(cx, Data::open(db.clone()), layout)
                .expect("open the main window")
        });
        let shell = Shell { window, main };
        shell.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-files").is_some()
        });
        shell.click(cx, "project-tab-files");
        shell.wait(cx, "the root rows", |s, cx| {
            s.find(cx, "file-row-README.md").is_some()
        });
        (shell, tmp)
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

        fn preview(&self, cx: &mut TestAppContext) -> Option<Kind> {
            self.main.read_with(cx, |m, _| m.file_preview(1))
        }

        /// Opens `path` and waits for `id` to show.
        fn show(&self, cx: &mut TestAppContext, path: &str, id: &str) {
            self.click(cx, &format!("file-row-{path}"));
            self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        }
    }

    #[gpui::test]
    fn markdown_previews_with_its_frontmatter_and_the_toggle_shows_the_editor(
        cx: &mut TestAppContext,
    ) {
        let (shell, _tmp) = open(cx);
        shell.show(cx, "README.md", "file-markdown");
        assert_eq!(shell.preview(cx), Some(Kind::Markdown));
        assert!(shell.find(cx, "file-frontmatter").is_some());
        assert!(shell.find(cx, "file-status").is_none(), "the editor is up");

        shell.click(cx, "file-preview-toggle");
        shell.wait(cx, "the editor", |s, cx| {
            s.find(cx, "file-status").is_some()
        });
        assert!(shell.find(cx, "file-markdown").is_none());
        assert!(
            shell
                .main
                .read_with(cx, |m, _| m.file_source(1, "README.md"))
        );
        assert_eq!(shell.preview(cx), None);

        // The toggle is per path and survives a trip to another file.
        shell.show(cx, "notes.txt", "file-status");
        assert!(shell.find(cx, "file-preview-toggle").is_none());
        shell.show(cx, "README.md", "file-status");
        shell.click(cx, "file-preview-toggle");
        shell.wait(cx, "the preview again", |s, cx| {
            s.find(cx, "file-markdown").is_some()
        });
    }

    #[gpui::test]
    fn a_csv_shows_as_a_table_and_an_html_file_in_the_web_box(cx: &mut TestAppContext) {
        let (shell, _tmp) = open(cx);
        shell.show(cx, "data.csv", "file-csv");
        assert_eq!(shell.preview(cx), Some(Kind::Csv(',')));
        assert!(
            shell.find(cx, "file-csv-note").is_none(),
            "3 rows is not short"
        );
        shell.show(cx, "page.html", "file-web");
        assert_eq!(shell.preview(cx), Some(Kind::Html));
        shell.show(cx, "clip.mp4", "file-media");
        assert_eq!(shell.preview(cx), Some(Kind::Media(MediaKind::Video)));
        assert!(shell.find(cx, "file-preview-toggle").is_none());
    }

    #[gpui::test]
    fn a_media_file_loads_the_player_page_in_the_web_view(cx: &mut TestAppContext) {
        let (shell, _tmp) = open(cx);
        let pages = Rc::new(RefCell::new(Vec::new()));
        let rec = pages.clone();
        let factory: SurfaceFactory =
            Rc::new(move |_, _| Ok(Box::new(Recorder(rec.clone())) as Box<dyn Surface>));
        shell.main.update(cx, |m, _| m.set_files_web(factory));

        shell.show(cx, "clip.mp4", "file-media");
        assert_eq!(shell.preview(cx), Some(Kind::Media(MediaKind::Video)));
        shell.wait(cx, "the video page", |_, _| {
            pages.borrow().iter().any(|p| p.contains("<video id=\"m\""))
        });
        {
            let page = pages.borrow().last().unwrap().clone();
            assert!(
                page.contains("/api/projects/1/files/raw?path=clip.mp4"),
                "{page}"
            );
            assert!(page.contains("media-src http://"), "{page}");
        }
        assert!(
            shell.find(cx, "file-web").is_none(),
            "the media box is not the html one"
        );

        shell.show(cx, "song.mp3", "file-media");
        assert_eq!(shell.preview(cx), Some(Kind::Media(MediaKind::Audio)));
        shell.wait(cx, "the audio page", |_, _| {
            pages.borrow().iter().any(|p| p.contains("<audio id=\"m\""))
        });
        // No notice that audio and video do not play.
        assert!(shell.find(cx, "file-preview-toggle").is_none());
    }

    #[gpui::test]
    fn an_image_decodes_off_thread_and_zooms(cx: &mut TestAppContext) {
        let (shell, _tmp) = open(cx);
        shell.show(cx, "logo.png", "file-image");
        assert_eq!(shell.preview(cx), Some(Kind::Image));
        let (img, view) = shell
            .main
            .read_with(cx, |m, _| m.file_image(1, "logo.png"))
            .unwrap();
        assert_eq!((img.w, img.h), (4., 3.));
        // A small image fits at its own size.
        assert_eq!(view.scale, 1.);

        shell.click(cx, "file-image-zoom-in");
        shell.wait(cx, "the zoom", |s, cx| {
            s.main
                .read_with(cx, |m, _| m.file_image(1, "logo.png"))
                .is_some_and(|(_, v)| (v.scale - 1.25).abs() < 1e-4)
        });
        shell.click(cx, "file-image-fit");
        shell.wait(cx, "the fit", |s, cx| {
            s.main
                .read_with(cx, |m, _| m.file_image(1, "logo.png"))
                .is_some_and(|(_, v)| v.scale == 1.)
        });

        // Bytes that do not decode say so.
        shell.show(cx, "broken.png", "file-image-failed");
    }
}
