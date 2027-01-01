use serde_json::{Value, json};

pub fn tools() -> Value {
    let path = |text: &str| json!({"type": "string", "description": text});
    let full = "Full path inside a shared folder";
    json!([
        tool(
            "list",
            "List a folder",
            "What is in a folder, folders first. Without a path, the folders the user shares and what you \
             can do in them: read, ask (changes wait for approval) or auto. Dates are in UTC.",
            true,
            json!({
                "path": path(full),
                "offset": {"type": "integer", "minimum": 0, "description": "Where to go on, from next_offset"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 1000, "default": 200},
            }),
            &[],
        ),
        tool(
            "search",
            "Find files",
            "Finds files and folders below a folder. All conditions have to fit.",
            true,
            json!({
                "path": path(full),
                "name": {"type": "string", "description": "Part of the name, or a pattern with * and ?. Case does not matter"},
                "kind": {"enum": ["file", "folder"]},
                "min_size": {"type": "integer", "minimum": 0, "description": "Bytes"},
                "max_size": {"type": "integer", "minimum": 0, "description": "Bytes"},
                "modified_after": {"type": "string", "description": "2026-01-31 or 2026-01-31T18:30:00Z, included"},
                "modified_before": {"type": "string", "description": "The same, not included"},
                "text": {"type": "string", "description": "Text in the file, up to 8 MiB per file. Case does not matter"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 1000, "default": 100},
            }),
            &["path"],
        ),
        tool(
            "read",
            "Read a file",
            "Part of a text file, or a small preview of a JPEG, PNG or WebP picture.",
            true,
            json!({
                "path": path(full),
                "from_line": {"type": "integer", "minimum": 1, "default": 1},
                "lines": {"type": "integer", "minimum": 1, "default": 500},
            }),
            &["path"],
        ),
        tool(
            "disk_usage",
            "See what takes space",
            "The size of everything in a folder, biggest first, and its biggest files. Sizes are in bytes.",
            true,
            json!({"path": path(full)}),
            &["path"],
        ),
        tool(
            "find_duplicates",
            "Find duplicates",
            "Files with exactly the same content below a folder, those that waste the most space first.",
            true,
            json!({
                "path": path(full),
                "min_size": {"type": "integer", "minimum": 1, "default": 1, "description": "Bytes"},
            }),
            &["path"],
        ),
        tool(
            "propose_changes",
            "Change files",
            "Moves, copies, trashes and creates folders as one batch that can be undone. Each operation sees \
             the result of the ones before it, and missing folders are created. In folders shared as \"ask\" \
             the user has to approve first. Put everything that belongs together in one call.",
            false,
            json!({
                "title": {"type": "string", "description": "What this does, in a few words for the user"},
                "ops": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "op": {"enum": ["move", "copy", "trash", "mkdir"]},
                            "from": path("For move and copy"),
                            "to": path("For move and copy: the new full path, including the name"),
                            "path": path("For trash and mkdir"),
                        },
                        "required": ["op"],
                        "additionalProperties": false,
                    },
                },
                "on_conflict": {
                    "enum": ["stop", "skip", "keep_both", "replace", "merge"],
                    "default": "stop",
                    "description": "When a name is taken. keep_both adds a number, replace trashes the old item, merge puts two folders together",
                },
                "only_preview": {"type": "boolean", "default": false, "description": "Only show the exact steps"},
            }),
            &["title", "ops"],
        ),
        tool(
            "check_proposal",
            "Check a proposal",
            "Whether the user approved a proposal that was waiting, and what came of it.",
            true,
            json!({"id": {"type": "string"}}),
            &["id"],
        ),
        tool(
            "undo",
            "Undo changes",
            "Puts back a batch that an agent made, by default the last one. Needs approval like any change.",
            false,
            json!({"batch": {"type": "string", "description": "From the result of propose_changes"}}),
            &[],
        ),
        tool(
            "get_selection",
            "See what the user selected",
            "The folder that is open in Nabu's window and the items selected in it, when the folder is shared. \
             Use it when the user says \"these files\" or \"this folder\".",
            true,
            json!({}),
            &[],
        ),
    ])
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    read_only: bool,
    properties: Value,
    required: &[&str],
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "openWorldHint": false,
        },
    })
}
