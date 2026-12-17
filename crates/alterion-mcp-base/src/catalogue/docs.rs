//! Alterion Open Docs' tools.
//!
//! Descriptions and argument schemas only; the application carries them out
//! (`aod-app/src/mcp/tools.rs`), and a test there checks that every tool
//! listed here has an implementation and nothing is implemented unlisted.
//!
//! The conventions every tool shares (how a paragraph, a place and a stretch
//! of text are named) are said once, in [`GUIDE`], and each description only
//! adds what is particular to it.

use serde_json::{Map, Value, json};

use super::{ToolSpec, object};

/// What the assistant is told about the application as a whole, as the
/// server's instructions.
pub const GUIDE: &str = "Alterion Open Docs is a desktop word processor (Word compatible: .docx, .odt, .rtf, .md and its own .aodx). These tools work on the document that is open in the running application, live: every edit appears in the user's window at once and is one step the user can undo. When Track Changes is on, your edits are recorded as tracked changes by the author \"AI assistant\", and comments you add carry that name too.\n\nConventions: paragraphs are numbered from 0 in reading order through the whole body, including the paragraphs inside table cells (read_text says which cell a paragraph is in). Numbers move as paragraphs are inserted or deleted, so read again after an edit that adds or removes paragraphs. An offset counts characters from the start of a paragraph; a picture or other object counts as one character and is shown as U+FFFC in the text you read. Text you read includes tracked deletions, so offsets line up with what is on screen.\n\nA place to insert is one of: `paragraph` with `offset` (inside the paragraph), `paragraph` with `position` before or after (a new paragraph beside it), `after_heading` (the text of a heading; add `end_of_section` to go after everything under it), or `at_end`. A stretch of text is one of: `paragraph` with optional `start` and `end`, and `to_paragraph` to run on to a later paragraph; `match` (text to find, with `occurrence` counting from 1, `match_case` and `regex`); `heading` (a heading and everything under it); or `use_selection` (what the user has selected). Lengths are text with a unit: `2.5cm`, `25mm`, `1in`, `72pt`; a bare number is millimetres. Colours are `RRGGBB`. Each call is all or nothing and one undo step.\n\nStart with get_document_info and get_outline, then read_text. Use get_selection to see what the user is pointing at, and wait_for_changes to follow what the user does while you work.";

fn whole(description: &str) -> Value {
    json!({"type": "integer", "minimum": 0, "description": description})
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn flag(description: &str) -> Value {
    json!({"type": "boolean", "description": description})
}

fn properties(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// The ways of naming a place to insert.
fn place() -> Map<String, Value> {
    properties(json!({
        "paragraph": whole("The paragraph, numbered from 0."),
        "offset": whole("Characters into the paragraph. Leave out to use the end of it, or give position instead."),
        "position": {"type": "string", "enum": ["before", "after"], "description": "A new paragraph before or after `paragraph`, rather than inside it."},
        "after_heading": text("The text of a heading. Inserts right after the heading."),
        "end_of_section": flag("With after_heading: after everything under the heading, before the next heading at its level or above."),
        "at_end": flag("At the end of the document.")
    }))
}

/// The ways of naming a stretch of text.
fn stretch() -> Map<String, Value> {
    properties(json!({
        "paragraph": whole("The first paragraph, numbered from 0."),
        "start": whole("Characters into `paragraph` where the stretch starts. Default 0."),
        "end": whole("Characters into the last paragraph where the stretch ends. Default its end."),
        "to_paragraph": whole("The last paragraph, when the stretch runs on past `paragraph`."),
        "match": text("Text to find; the stretch is that occurrence of it."),
        "occurrence": {"type": "integer", "minimum": 1, "description": "Which occurrence of `match`, counting from 1. Default 1."},
        "match_case": flag("With match: case must match. Default false."),
        "regex": flag("With match: it is a regular expression (Rust syntax). Default false."),
        "heading": text("The text of a heading: the heading and everything under it."),
        "use_selection": flag("What the user has selected in the window.")
    }))
}

fn with(mut base: Map<String, Value>, extra: Value) -> Map<String, Value> {
    base.extend(properties(extra));
    base
}

fn schema(properties: Map<String, Value>, required: &[&str]) -> Value {
    object(Value::Object(properties), required)
}

fn kind_of_list() -> Value {
    json!({"type": "string", "enum": ["bullet", "number"], "description": "Bullets or numbers. Default bullet."})
}

fn absolute_path(description: &str) -> Value {
    text(&format!("{description} An absolute path."))
}

pub fn tools() -> Vec<ToolSpec> {
    let mut tools = vec![
        // ---- reading -----------------------------------------------------
        ToolSpec::read(
            "get_document_info",
            "Document overview",
            "The open document: title, file, whether it has unsaved changes, counts of paragraphs, words, characters, sections, tables, comments and tracked changes, whether Track Changes is on, whether it is read only or protected, and whether undo and redo are available.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "get_outline",
            "Outline",
            "The headings in order: paragraph number, level (1 is the top), text and style. The quickest way to find your way around a document.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "read_text",
            "Read text",
            "Paragraphs with their numbers, text and paragraph style, a page at a time. Each says its heading level, list level and table cell where it has one. With `styles`, each paragraph also lists its runs with their direct formatting (bold, italic, underline, strike, size, font, colour, highlight, character style), tracked changes and comment ids.",
            schema(
                properties(json!({
                    "from_paragraph": whole("The first paragraph. Default 0."),
                    "to_paragraph": whole("The last paragraph, included."),
                    "heading": text("Instead of numbers: the heading and everything under it."),
                    "limit": {"type": "integer", "minimum": 1, "maximum": 2000, "description": "How many paragraphs at most. Default 200."},
                    "styles": flag("Include each paragraph's runs and their formatting. Default false.")
                })),
                &[],
            ),
        ),
        ToolSpec::read(
            "find",
            "Find",
            "Every place some text appears, as paragraph, start and end, with the text around it. Matches do not cross paragraph ends.",
            schema(
                properties(json!({
                    "query": text("What to find."),
                    "regex": flag("The query is a regular expression (Rust syntax). Default false."),
                    "match_case": flag("Case must match. Default false."),
                    "whole_word": flag("Only whole words. Default false."),
                    "limit": {"type": "integer", "minimum": 1, "maximum": 1000, "description": "How many matches at most. Default 100."}
                })),
                &["query"],
            ),
        ),
        ToolSpec::read(
            "get_selection",
            "What the user has selected",
            "Where the user's caret is and what they have selected: which part of the document (the body, a header, a footer), the paragraph and offset at each end, and the selected text.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "get_styles",
            "Styles",
            "The paragraph and character styles the document defines, with which are in use, and the built-in styles that can be applied by name although the document does not define them yet (they are added when used).",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "list_comments",
            "List comments",
            "Every comment thread in document order: id, author, date, text, whether it is resolved, the paragraph and text it is on, and its replies.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "list_revisions",
            "List tracked changes",
            "Every tracked change in reading order: its index (for accept_revision and reject_revision), kind (inserted, deleted, formatted, moved_from, moved_to), author, date, paragraph, start, end and text.",
            object(json!({}), &[]),
        ),
        // ---- editing text ------------------------------------------------
        ToolSpec::edit(
            "insert_text",
            "Insert text",
            "Insert text at a place. Inside a paragraph it takes the formatting of the text around it; a line break (\\n) starts a new paragraph in the same style. With position, after_heading or at_end the text becomes new paragraphs.",
            schema(with(place(), json!({"text": text("The text to insert.")})), &["text"]),
        ),
        ToolSpec::edit(
            "replace_text",
            "Replace text",
            "Replace a stretch of text with new text, which takes the formatting of the start of what it replaces. With `match` and `all`, every occurrence is replaced and the count returned; with regex, `$1` in the text is the first group.",
            schema(
                with(stretch(), json!({
                    "text": text("The new text. Empty deletes."),
                    "all": flag("With match: every occurrence rather than one.")
                })),
                &["text"],
            ),
        )
        .destructive(),
        ToolSpec::edit(
            "delete_range",
            "Delete",
            "Delete a stretch of text. A stretch of whole paragraphs (paragraph and to_paragraph with no start or end, or a heading) removes the paragraphs themselves, tables between them included.",
            schema(stretch(), &[]),
        )
        .destructive(),
        ToolSpec::edit(
            "apply_style",
            "Apply a paragraph style",
            "Give every paragraph the stretch touches a paragraph style, by its name as get_styles lists it (\"Heading 2\", \"Quote\", \"Normal\").",
            schema(with(stretch(), json!({"style": text("The style name.")})), &["style"]),
        ),
        ToolSpec::edit(
            "format_text",
            "Format text",
            "Change the direct formatting of a stretch of text. Give only what should change; false turns a mark off.",
            schema(
                with(stretch(), json!({
                    "bold": flag("Bold."),
                    "italic": flag("Italic."),
                    "underline": flag("Underlined."),
                    "strike": flag("Struck through."),
                    "colour": text("Text colour, `RRGGBB`, or `auto`."),
                    "size": {"type": "number", "minimum": 1, "maximum": 1638, "description": "Size in points."},
                    "font": text("Font family name."),
                    "highlight": text("A highlighter colour name (yellow, green, cyan, magenta, blue, red, darkBlue, darkCyan, darkGreen, darkMagenta, darkRed, darkYellow, darkGray, lightGray, black), or `none`.")
                })),
                &[],
            ),
        ),
        // ---- adding blocks -----------------------------------------------
        ToolSpec::edit(
            "insert_heading",
            "Insert a heading",
            "A new heading paragraph at a place, in the built-in Heading style of its level.",
            schema(
                with(place(), json!({
                    "text": text("The heading."),
                    "level": {"type": "integer", "minimum": 1, "maximum": 9, "description": "1 is the top level. Default 1."}
                })),
                &["text"],
            ),
        ),
        ToolSpec::edit(
            "insert_paragraph",
            "Insert paragraphs",
            "New paragraphs at a place, one per line of text, in a paragraph style (default Normal).",
            schema(
                with(place(), json!({
                    "text": text("The text. Each line (\\n) is a paragraph."),
                    "style": text("A paragraph style name.")
                })),
                &["text"],
            ),
        ),
        ToolSpec::edit(
            "insert_list",
            "Insert a list",
            "A bulleted or numbered list at a place, one paragraph per item. Items can be indented with `level`.",
            schema(
                with(place(), json!({
                    "items": {
                        "type": "array",
                        "minItems": 1,
                        "description": "The items: text, or {text, level} with level 1 to 9.",
                        "items": {"anyOf": [
                            {"type": "string"},
                            {"type": "object", "properties": {"text": {"type": "string"}, "level": {"type": "integer", "minimum": 1, "maximum": 9}}, "required": ["text"], "additionalProperties": false}
                        ]}
                    },
                    "kind": kind_of_list()
                })),
                &["items"],
            ),
        ),
        ToolSpec::edit(
            "insert_table",
            "Insert a table",
            "A table at a place, with a plain grid, filled from `cells` row by row where given. Returns the table's index for set_table_cell. Inserting a table is not recorded as a tracked change.",
            schema(
                with(place(), json!({
                    "rows": {"type": "integer", "minimum": 1, "maximum": 500, "description": "How many rows. Default: as many as cells has."},
                    "cols": {"type": "integer", "minimum": 1, "maximum": 63, "description": "How many columns. Default: the longest row of cells."},
                    "cells": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}, "description": "The text of each cell, row by row."},
                    "header_row": flag("The first row repeats at the top of each page as a header row.")
                })),
                &[],
            ),
        ),
        ToolSpec::edit(
            "set_table_cell",
            "Set a table cell",
            "Replace what one table cell says. Tables are numbered from 0 in reading order; rows and columns from 0.",
            schema(
                properties(json!({
                    "table": whole("The table."),
                    "row": whole("The row."),
                    "col": whole("The cell in the row."),
                    "text": text("The new text. Each line (\\n) is a paragraph.")
                })),
                &["table", "row", "col", "text"],
            ),
        ),
        ToolSpec::edit(
            "insert_page_break",
            "Insert a page break",
            "Start a new page at a place: inside a paragraph it splits the paragraph there; at the start of a paragraph (or with position before) that paragraph starts the new page.",
            schema(place(), &[]),
        ),
        ToolSpec::edit(
            "insert_footnote",
            "Insert a footnote",
            "A footnote or endnote reference at a place (default the end of the paragraph), with the note's text.",
            schema(
                with(place(), json!({
                    "text": text("What the note says."),
                    "kind": {"type": "string", "enum": ["footnote", "endnote"], "description": "Default footnote."}
                })),
                &["text"],
            ),
        ),
        ToolSpec::edit(
            "insert_toc",
            "Insert a table of contents",
            "A table of contents built from the headings, with a title, at a place in the body (not in a table). An existing table of contents is replaced when `replace` is true.",
            schema(
                with(place(), json!({
                    "title": text("The title above it. Default \"Contents\"; empty for none."),
                    "levels": {"type": "integer", "minimum": 1, "maximum": 9, "description": "Heading levels to include, from 1. Default 3."},
                    "replace": flag("Replace the table of contents the document already has.")
                })),
                &[],
            ),
        ),
        ToolSpec::edit(
            "update_fields",
            "Update fields",
            "Work out every field again: tables of contents, page numbers, dates, cross-references. Returns how many were updated and how many are locked.",
            object(json!({}), &[]),
        ),
        ToolSpec::edit(
            "set_page_setup",
            "Page setup",
            "Change the paper, orientation, margins or columns of one section or of all of them.",
            schema(
                properties(json!({
                    "section": whole("The section, from 0. Default every section."),
                    "paper": {"type": "string", "enum": ["a3", "a4", "a5", "letter", "legal"], "description": "Paper size."},
                    "orientation": {"type": "string", "enum": ["portrait", "landscape"]},
                    "margin_top": text("Top margin, such as 2.5cm."),
                    "margin_bottom": text("Bottom margin."),
                    "margin_left": text("Left margin."),
                    "margin_right": text("Right margin."),
                    "columns": {"type": "integer", "minimum": 1, "maximum": 12, "description": "Newspaper columns."}
                })),
                &[],
            ),
        ),
        // ---- review ------------------------------------------------------
        ToolSpec::edit(
            "add_comment",
            "Add a comment",
            "A comment on a stretch of text, by \"AI assistant\". Returns its id.",
            schema(with(stretch(), json!({"text": text("What the comment says.")})), &["text"]),
        ),
        ToolSpec::edit(
            "reply_comment",
            "Reply to a comment",
            "A reply in a comment's thread, by \"AI assistant\".",
            schema(properties(json!({"id": whole("The comment."), "text": text("The reply.")})), &["id", "text"]),
        ),
        ToolSpec::edit(
            "resolve_comment",
            "Resolve a comment",
            "Mark a comment's whole thread resolved, or open it again with done false.",
            schema(properties(json!({"id": whole("The comment."), "done": flag("Default true.")})), &["id"]),
        ),
        ToolSpec::edit(
            "accept_revision",
            "Accept tracked changes",
            "Accept one tracked change by its index from list_revisions, every change by one author, or all of them.",
            schema(
                properties(json!({
                    "index": whole("The change."),
                    "author": text("Every change by this author."),
                    "all": flag("Every change.")
                })),
                &[],
            ),
        ),
        ToolSpec::edit(
            "reject_revision",
            "Reject tracked changes",
            "Reject one tracked change by its index from list_revisions, every change by one author, or all of them.",
            schema(
                properties(json!({
                    "index": whole("The change."),
                    "author": text("Every change by this author."),
                    "all": flag("Every change.")
                })),
                &[],
            ),
        )
        .destructive(),
        ToolSpec::edit(
            "set_track_changes",
            "Track Changes",
            "Turn Track Changes on or off for the document. While on, every edit, yours included, is recorded as a tracked change.",
            schema(properties(json!({"on": flag("On or off.")})), &["on"]),
        ),
        // ---- history and files -------------------------------------------
        ToolSpec::edit(
            "undo",
            "Undo",
            "Take back the last change, whoever made it.",
            object(json!({}), &[]),
        )
        .destructive(),
        ToolSpec::edit(
            "redo",
            "Redo",
            "Put back the change undo last took back.",
            object(json!({}), &[]),
        ),
        ToolSpec::edit(
            "save",
            "Save",
            "Save the document to its file, or to `path` (the extension picks the format: .docx, .odt, .rtf, .md, .html, .txt, .aodx). Refuses to replace a different existing file unless overwrite is true.",
            schema(
                properties(json!({
                    "path": absolute_path("Where to save instead of the document's own file."),
                    "overwrite": flag("Replace a file already at path.")
                })),
                &[],
            ),
        ),
        ToolSpec::edit(
            "export_pdf",
            "Export as PDF",
            "Write the document as a PDF, laid out as it is on screen. The document itself is not changed.",
            schema(
                properties(json!({
                    "path": absolute_path("The PDF to write."),
                    "overwrite": flag("Replace a file already there.")
                })),
                &["path"],
            ),
        ),
    ];
    for tool in super::common() {
        // The shared wording speaks of a plan; this is a document.
        if tool.name == "wait_for_changes" {
            tools.push(ToolSpec {
                description: "Long poll for what the user has done in the application since a cursor: edits to the document (which paragraphs changed, with their new text), comments added or resolved, Track Changes switched, the selection moving, and documents opened or saved. Your own edits are not reported back to you. Call it with no `since` to get the current cursor (it waits for the next change, up to the timeout), then pass the returned `cursor` as `since` next time. If `missed` is true, changes were dropped from the history kept: read the document again. If `more` is true, call again at once.",
                ..tool
            });
        } else {
            tools.push(tool);
        }
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_unique_name_and_an_object_schema() {
        let tools = tools();
        let mut names: Vec<&str> = tools.iter().map(|tool| tool.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "a name is used twice");
        for tool in &tools {
            assert_eq!(tool.schema["type"], "object", "{}", tool.name);
            assert!(!tool.description.is_empty(), "{}", tool.name);
            assert!(!tool.description.contains('\u{2014}'), "{}", tool.name);
            for required in tool.schema["required"].as_array().into_iter().flatten() {
                let name = required.as_str().expect("a field name");
                assert!(tool.schema["properties"].get(name).is_some(), "{} requires {name}, which it does not describe", tool.name);
            }
        }
        assert!(!GUIDE.contains('\u{2014}'));
    }
}
