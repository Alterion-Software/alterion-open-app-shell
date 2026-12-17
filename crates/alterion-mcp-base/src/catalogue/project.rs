//! Alterion Open Project's tools.
//!
//! Descriptions and argument schemas only; the application carries them out
//! (`aop-app/src/mcp/tools.rs`), and a test there checks that every tool
//! listed here has an implementation and nothing is implemented unlisted.
//!
//! The conventions every tool shares are said once, in [`GUIDE`], and each
//! description only adds what is particular to it.

use serde_json::{Value, json};

use super::{ToolSpec, object};

/// What the assistant is told about the application as a whole, as the
/// server's instructions.
pub const GUIDE: &str = "Alterion Open Project is a desktop project scheduler (critical path engine, Gantt chart). These tools work on the plan that is open in the running application, live: every edit appears in the user's grid and Gantt chart at once, is one step the user can undo, and is written to the plan's change log under the author \"AI assistant\". The scheduler recalculates dates after every edit; set durations, links and constraints and let it work out start and finish.\n\nConventions: tasks are named by `uid`, a unique id that stays the same while rows move; `row` is the number in the ID column, which changes as rows are inserted. Resources are named by `uid` or by name. Durations and work are text: `3d`, `4h`, `2w`, `1mo`, `30m`; a bare number means days. Lags are text too: `2d`, `-1d` (a lead), `50%` (of the predecessor), `3ed` (elapsed days, nights and weekends included). Dates are `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`, in the plan's local time. Units are percentages: 100 is full time. Outline level 1 is the top level. Batch tools are one undo step and are all or nothing: if any item is invalid, or the result would not schedule (a link loop), nothing changes and the error says which item.\n\nStart with get_project and list_tasks. Use get_selection to see what the user is pointing at and select_tasks or scroll_to to show them what you mean. Use wait_for_changes to follow what the user does while you work.";

fn uid(description: &str) -> Value {
    json!({"type": "integer", "minimum": 1, "description": description})
}

fn uids(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "integer", "minimum": 1}, "minItems": 1, "description": description})
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn date(description: &str) -> Value {
    json!({"type": "string", "description": format!("{description} `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`.")})
}

fn resource_ref() -> Value {
    json!({
        "description": "The resource's uid, or its name exactly as on the resource sheet.",
        "anyOf": [{"type": "integer", "minimum": 1}, {"type": "string"}]
    })
}

fn constraint() -> Value {
    json!({
        "type": "object",
        "description": "When the task may be scheduled. Leave out to keep it as soon as possible.",
        "properties": {
            "type": {"type": "string", "enum": ["asap", "alap", "snet", "snlt", "fnet", "fnlt", "mso", "mfo"],
                     "description": "As soon as possible, as late as possible, start no earlier/later than, finish no earlier/later than, must start on, must finish on."},
            "date": date("Required for every type but asap and alap.")
        },
        "required": ["type"],
        "additionalProperties": false
    })
}

fn accrual(description: &str) -> Value {
    json!({"type": "string", "enum": ["start", "prorated", "end"],
           "description": format!("{description} At the start, spread over the task (the default), or at the end.")})
}

fn link_type() -> Value {
    json!({"type": "string", "enum": ["FS", "SS", "FF", "SF"], "description": "Finish-to-start (the default), start-to-start, finish-to-finish or start-to-finish."})
}

fn lag() -> Value {
    text("Lag, or a lead when negative: `2d`, `-1d`, `50%`, `3ed`. Default none.")
}

/// The fields a task can be given when created and changed afterwards.
fn task_fields() -> serde_json::Map<String, Value> {
    let fields = json!({
        "name": text("The task name."),
        "duration": text("Working time, such as `3d` or `4h`. `0d` makes a milestone."),
        "milestone": {"type": "boolean", "description": "A zero length marker. True sets the duration to 0."},
        "start": date("Pins the start: an auto scheduled task gets a start-no-earlier-than constraint, a manual one starts here."),
        "finish": date("Pins the finish with a finish-no-earlier-than constraint."),
        "constraint": constraint(),
        "deadline": {"description": "A date the task should finish by, shown as a marker; null clears it. Does not move the task.",
                     "anyOf": [{"type": "string"}, {"type": "null"}]},
        "notes": text("Free text notes. Replaces any notes already there."),
        "mode": {"type": "string", "enum": ["auto", "manual"], "description": "Auto: the scheduler places the task by its links and constraints. Manual: it stays where it is put."},
        "percent_complete": {"type": "integer", "minimum": 0, "maximum": 100, "description": "How much is done."},
        "active": {"type": "boolean", "description": "False keeps the task in the plan but out of the schedule."},
        "priority": {"type": "integer", "minimum": 0, "maximum": 1000, "description": "Levelling priority, 500 by default."},
        "fixed_cost": {"type": "number", "minimum": 0, "description": "A cost the task carries whatever is booked on it, such as a fee or a fixed price. Added to the cost of its resources."},
        "fixed_cost_accrual": accrual("When the fixed cost counts as spent."),
        "calendar": {"description": "A calendar from list_calendars that this task is worked to instead of the project's; null or an empty string puts it back on the project calendar.",
                     "anyOf": [{"type": "string"}, {"type": "null"}]}
    });
    match fields {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    }
}

fn create_item() -> Value {
    let mut properties = task_fields();
    properties.insert("parent".into(), uid("Put the task under this existing summary or task, as its last child."));
    properties.insert(
        "parent_index".into(),
        json!({"type": "integer", "minimum": 0, "description": "Put the task under an earlier item of this same batch, counting from 0. Use it to build a whole outline in one call."}),
    );
    properties.insert(
        "outline_level".into(),
        json!({"type": "integer", "minimum": 1, "description": "Outline level when there is no parent, 1 being the top. Default: the level of the row the task is inserted above, or 1 at the end."}),
    );
    properties.insert(
        "predecessors".into(),
        json!({
            "type": "array",
            "description": "Tasks this one waits on.",
            "items": {
                "type": "object",
                "properties": {
                    "uid": uid("An existing task."),
                    "index": {"type": "integer", "minimum": 0, "description": "An earlier item of this batch, counting from 0."},
                    "type": link_type(),
                    "lag": lag()
                },
                "additionalProperties": false
            }
        }),
    );
    properties.insert(
        "resources".into(),
        json!({
            "type": "array",
            "description": "People or things to book on the task. They must already be on the resource sheet.",
            "items": {
                "type": "object",
                "properties": {"resource": resource_ref(), "units": {"type": "number", "minimum": 0, "description": "Percent for a work resource, default 100. For a material, the quantity used, default 1. For a cost resource, the amount, default its standard rate."}},
                "required": ["resource"],
                "additionalProperties": false
            }
        }),
    );
    json!({"type": "object", "properties": properties, "required": ["name"], "additionalProperties": false})
}

fn update_item() -> Value {
    let mut properties = task_fields();
    properties.insert("uid".into(), uid("The task to change."));
    json!({"type": "object", "properties": properties, "required": ["uid"], "additionalProperties": false})
}

fn resource_fields(with_uid: bool) -> Value {
    let mut properties = match json!({
        "name": text("The name on the resource sheet. Must be unique."),
        "initials": text("Short form shown on bars."),
        "type": {"type": "string", "enum": ["work", "material", "cost"], "description": "Work (people, equipment booked by time), material (consumed by quantity) or cost. Default work."},
        "max_units": {"type": "number", "minimum": 0, "description": "Capacity in percent: 100 is one full time person, 300 three of them."},
        "standard_rate": {"type": "number", "minimum": 0, "description": "Cost per hour of work, per unit for a material. A cost resource's amount per unit booked; a new cost resource defaults to 1, so its units are the amount."},
        "overtime_rate": {"type": "number", "minimum": 0, "description": "Cost per hour of overtime."},
        "cost_per_use": {"type": "number", "minimum": 0, "description": "A fixed cost each time the resource is booked."},
        "group": text("A team or department."),
        "email": text("Email address."),
        "material_label": text("The unit a material is counted in, such as `t` or `m3`."),
        "calendar": {"description": "A calendar from list_calendars this resource works to instead of the project's; null or an empty string puts it back on the project calendar.",
                     "anyOf": [{"type": "string"}, {"type": "null"}]},
        "accrue_at": accrual("When this resource's cost counts as spent.")
    }) {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    let required: &[&str] = if with_uid {
        properties.insert("uid".into(), uid("The resource to change."));
        &["uid"]
    } else {
        &["name"]
    };
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn assignment(with_amounts: bool) -> Value {
    let mut properties = json!({
        "task": uid("The task."),
        "resource": resource_ref()
    });
    if with_amounts {
        properties["units"] = json!({"type": "number", "minimum": 0, "description": "Work resource: percent of its time, default 100. Material: the quantity used, default 1. Cost resource: amount booked, in units of its standard rate (the amount itself for a new cost resource)."});
        properties["cost"] = json!({"type": "number", "minimum": 0, "description": "Cost resources only: the amount this booking costs, such as a fee or an instalment. Sets units from the resource's standard rate."});
        properties["work"] = text("Total work on this assignment, such as `16h`. Leave out to let it follow the duration.");
    }
    json!({"type": "object", "properties": properties, "required": ["task", "resource"], "additionalProperties": false})
}

fn shifts() -> Value {
    json!({
        "type": "array",
        "description": "Working periods in the day, in order, such as 08:00 to 12:00 and 13:00 to 17:00.",
        "items": {
            "type": "object",
            "properties": {"start": text("`HH:MM`"), "end": text("`HH:MM`")},
            "required": ["start", "end"],
            "additionalProperties": false
        }
    })
}

fn path(description: &str) -> Value {
    json!({"type": "string", "description": format!("{description} An absolute path.")})
}

/// Every tool, in the order the assistant is shown them.
pub fn tools() -> Vec<ToolSpec> {
    let mut tools = vec![
        // ---- reading -----------------------------------------------------
        ToolSpec::read(
            "get_project",
            "Project overview",
            "The open plan: name, file, whether it has unsaved changes, start and finish, how it is scheduled, the calendar, status date, task and resource counts, whether a baseline is set, and any scheduling error.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "list_tasks",
            "List tasks",
            "Tasks in outline order, a page at a time. Default fields: uid, row, name, outline_level, summary, milestone, duration, start, finish, percent_complete, critical, predecessors, resources. Ask for others with `fields`: wbs, mode, constraint, deadline, notes, total_slack, free_slack, work, cost, baseline_start, baseline_finish, active, priority, parent.",
            object(
                json!({
                    "offset": {"type": "integer", "minimum": 0, "description": "How many matching tasks to skip. Default 0."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 1000, "description": "How many to return. Default 200."},
                    "fields": {"type": "array", "items": {"type": "string"}, "description": "Which fields to include. uid is always included."},
                    "uids": uids("Only these tasks."),
                    "text": text("Only tasks whose name contains this, ignoring case."),
                    "max_outline_level": {"type": "integer", "minimum": 1, "description": "Only tasks at this outline level or above, such as 1 for the top level."},
                    "parent": uid("Only the tasks under this one, at any depth."),
                    "critical_only": {"type": "boolean", "description": "Only tasks on the critical path."}
                }),
                &[],
            ),
        ),
        ToolSpec::read(
            "get_task",
            "Task details",
            "Everything about one task: its fields, its predecessors and successors with link type and lag, its assignments, its parent and children, and its baseline.",
            object(json!({"uid": uid("The task.")}), &["uid"]),
        ),
        ToolSpec::read(
            "list_resources",
            "List resources",
            "The resource sheet: each resource's uid, name, type, capacity, rates, group, and the tasks it is booked on with units and work. Over allocated resources are marked.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "list_calendars",
            "List calendars",
            "The project calendar and the other base calendars: working hours for each day of the week and the exceptions (holidays, closures, extra working days).",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "get_critical_path",
            "Critical path",
            "The chain of tasks that sets the finish date, in order, with the link between each pair, and how long the chain runs.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "get_schedule_summary",
            "Schedule summary",
            "Totals for the plan: start, finish, duration, work, cost, percent complete, how many tasks are critical, the tasks with the least slack, and over allocated resources.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "get_selection",
            "What the user has selected",
            "The rows the user has selected in the grid, as tasks with uid, row and name, the first one being where the cursor is.",
            object(json!({}), &[]),
        ),
        ToolSpec::read(
            "list_templates",
            "List templates",
            "The starter templates new_project can build a plan from, with their ids and what each is for.",
            object(json!({}), &[]),
        ),
        // ---- tasks -------------------------------------------------------
        ToolSpec::edit(
            "create_tasks",
            "Create tasks",
            "Add tasks, as one undo step. Items go in order at `position` (default the end of the plan); an item with a parent goes in as the last child of that parent instead. Build a whole outline in one call with parent_index and link the new tasks with predecessors that use index. Returns each new task's uid and row.",
            object(
                json!({
                    "tasks": {"type": "array", "minItems": 1, "items": create_item()},
                    "position": {
                        "type": "object",
                        "description": "Where items without a parent go: above `before`, or below `after` and everything under it. Default the end.",
                        "properties": {"before": uid("Insert above this task."), "after": uid("Insert below this task and its children.")},
                        "additionalProperties": false
                    }
                }),
                &["tasks"],
            ),
        ),
        ToolSpec::edit(
            "update_tasks",
            "Change tasks",
            "Change fields of one or more tasks, as one undo step. Only the fields given change.",
            object(json!({"tasks": {"type": "array", "minItems": 1, "items": update_item()}}), &["tasks"]),
        ),
        ToolSpec::edit(
            "delete_tasks",
            "Delete tasks",
            "Delete tasks, each with everything under it, and their links. One undo step.",
            object(json!({"uids": uids("The tasks to delete.")}), &["uids"]),
        )
        .destructive(),
        ToolSpec::edit(
            "indent_tasks",
            "Indent tasks",
            "Move tasks one outline level deeper, under the task above, carrying their children. The task above becomes a summary.",
            object(json!({"uids": uids("The tasks to indent.")}), &["uids"]),
        ),
        ToolSpec::edit(
            "outdent_tasks",
            "Outdent tasks",
            "Move tasks one outline level up, carrying their children.",
            object(json!({"uids": uids("The tasks to outdent.")}), &["uids"]),
        ),
        ToolSpec::edit(
            "move_tasks",
            "Move tasks",
            "Move tasks, each with its children, so they sit in the order given above `before`, below `after` (and its children), or at the end. Their outline level is set to match where they land.",
            object(
                json!({
                    "uids": uids("The tasks to move, in the order they should end up."),
                    "before": uid("Move above this task."),
                    "after": uid("Move below this task and its children.")
                }),
                &["uids"],
            ),
        ),
        ToolSpec::edit(
            "link_tasks",
            "Link tasks",
            "Add dependencies. A link between a pair that is already linked is replaced. Refused, with nothing changed, if it would make a loop.",
            object(
                json!({"links": {"type": "array", "minItems": 1, "items": {
                    "type": "object",
                    "properties": {"predecessor": uid("The task that comes first."), "successor": uid("The task that waits."), "type": link_type(), "lag": lag()},
                    "required": ["predecessor", "successor"],
                    "additionalProperties": false
                }}}),
                &["links"],
            ),
        ),
        ToolSpec::edit(
            "unlink_tasks",
            "Unlink tasks",
            "Remove dependencies between pairs of tasks.",
            object(
                json!({"links": {"type": "array", "minItems": 1, "items": {
                    "type": "object",
                    "properties": {"predecessor": uid("The task that comes first."), "successor": uid("The task that waits.")},
                    "required": ["predecessor", "successor"],
                    "additionalProperties": false
                }}}),
                &["links"],
            ),
        )
        .destructive(),
        // ---- resources ---------------------------------------------------
        ToolSpec::edit(
            "create_resources",
            "Create resources",
            "Add people, equipment, materials or cost items to the resource sheet. Returns each one's uid.",
            object(json!({"resources": {"type": "array", "minItems": 1, "items": resource_fields(false)}}), &["resources"]),
        ),
        ToolSpec::edit(
            "update_resources",
            "Change resources",
            "Change fields of resources. Only the fields given change.",
            object(json!({"resources": {"type": "array", "minItems": 1, "items": resource_fields(true)}}), &["resources"]),
        ),
        ToolSpec::edit(
            "delete_resources",
            "Delete resources",
            "Remove resources from the sheet and from every task they are booked on.",
            object(json!({"uids": uids("The resources to delete.")}), &["uids"]),
        )
        .destructive(),
        ToolSpec::edit(
            "assign_resources",
            "Assign resources",
            "Book resources onto tasks. Booking one that is already on the task changes its units instead.",
            object(json!({"assignments": {"type": "array", "minItems": 1, "items": assignment(true)}}), &["assignments"]),
        ),
        ToolSpec::edit(
            "update_assignments",
            "Change assignments",
            "Change the units or work of existing bookings.",
            object(json!({"assignments": {"type": "array", "minItems": 1, "items": assignment(true)}}), &["assignments"]),
        ),
        ToolSpec::edit(
            "unassign_resources",
            "Unassign resources",
            "Take resources off tasks.",
            object(json!({"assignments": {"type": "array", "minItems": 1, "items": assignment(false)}}), &["assignments"]),
        )
        .destructive(),
        // ---- calendars and the project -----------------------------------
        ToolSpec::edit(
            "create_calendar",
            "Create calendar",
            "Add a base calendar to the plan, as a copy of another (default the project calendar) or as the standard Monday to Friday week. Point tasks or resources at it with their `calendar` field, and shape it with set_working_time and set_calendar_exceptions. Returns the name it got, which has a number added if the name was taken.",
            object(
                json!({
                    "name": text("The new calendar's name."),
                    "copy_from": text("A calendar to copy the week and exceptions from. Default the project calendar."),
                    "standard": {"type": "boolean", "description": "Start from the standard Monday to Friday, 08:00 to 17:00 week with no exceptions instead of a copy."}
                }),
                &["name"],
            ),
        ),
        ToolSpec::edit(
            "delete_calendar",
            "Delete calendar",
            "Remove a base calendar. Tasks and resources that used it go back to the project calendar. The project calendar itself cannot be deleted.",
            object(json!({"name": text("The calendar to delete.")}), &["name"]),
        )
        .destructive(),
        ToolSpec::edit(
            "set_working_time",
            "Set working hours",
            "Change the working week of a calendar: which days are worked and the hours on each.",
            object(
                json!({
                    "calendar": text("The calendar's name. Default the project calendar."),
                    "days": {"type": "array", "minItems": 1, "items": {
                        "type": "object",
                        "properties": {
                            "day": {"type": "string", "enum": ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"]},
                            "working": {"type": "boolean", "description": "False makes it a day off."},
                            "shifts": shifts()
                        },
                        "required": ["day", "working"],
                        "additionalProperties": false
                    }}
                }),
                &["days"],
            ),
        ),
        ToolSpec::edit(
            "set_calendar_exceptions",
            "Holidays and exceptions",
            "Add or remove exceptions to a calendar's working week: holidays and closures (not working), or extra working days with their own hours.",
            object(
                json!({
                    "calendar": text("The calendar's name. Default the project calendar."),
                    "add": {"type": "array", "items": {
                        "type": "object",
                        "properties": {
                            "name": text("What it is, such as `Christmas`. Must be unique in the calendar."),
                            "start": date("First day."),
                            "finish": date("Last day, the same as start for one day."),
                            "working": {"type": "boolean", "description": "Default false, a day off."},
                            "shifts": shifts()
                        },
                        "required": ["name", "start", "finish"],
                        "additionalProperties": false
                    }},
                    "remove": {"type": "array", "items": {"type": "string"}, "description": "Names of exceptions to remove."}
                }),
                &[],
            ),
        ),
        ToolSpec::edit(
            "set_project_info",
            "Project information",
            "Change the plan's own details: its name, start (or finish, when scheduling backwards from it), which of the two it is scheduled from, the status date, and who it is by.",
            object(
                json!({
                    "name": text("The plan's title."),
                    "start": date("When the plan starts."),
                    "finish": date("When the plan must finish. Only used when scheduling from the finish."),
                    "schedule_from": {"type": "string", "enum": ["start", "finish"]},
                    "status_date": {"description": "The date progress is reported up to; null clears it.", "anyOf": [{"type": "string"}, {"type": "null"}]},
                    "author": text("Author."),
                    "company": text("Company."),
                    "manager": text("Manager."),
                    "subject": text("Subject.")
                }),
                &[],
            ),
        ),
        ToolSpec::edit(
            "set_baseline",
            "Set baseline",
            "Save every task's current start, finish, duration, work and cost as the baseline to track against, replacing any baseline already set.",
            object(json!({}), &[]),
        ),
        ToolSpec::edit(
            "clear_baseline",
            "Clear baseline",
            "Remove the baseline from every task.",
            object(json!({}), &[]),
        )
        .destructive(),
        // ---- what the user sees ------------------------------------------
        ToolSpec::edit(
            "select_tasks",
            "Select tasks",
            "Select rows in the user's grid, to show them which tasks you mean. The first is scrolled into view. Not an edit: nothing is logged or undone.",
            object(json!({"uids": uids("The tasks to select.")}), &["uids"]),
        ),
        ToolSpec::edit(
            "scroll_to",
            "Show a task",
            "Select one task and scroll the grid and the Gantt chart to it.",
            object(json!({"uid": uid("The task to show.")}), &["uid"]),
        ),
        ToolSpec::edit("undo", "Undo", "Take back the last change, whoever made it, as the Undo button does.", object(json!({}), &[])),
        ToolSpec::edit("redo", "Redo", "Put back the last change undone.", object(json!({}), &[])),
        // ---- files -------------------------------------------------------
        ToolSpec::edit("save", "Save", "Save the plan to its file. A plan that has never been saved needs save_as.", object(json!({}), &[])),
        ToolSpec::edit(
            "save_as",
            "Save as",
            "Save the plan to a new file, which becomes the plan's file. `.aprj` is added if missing.",
            object(
                json!({
                    "path": path("Where to save."),
                    "overwrite": {"type": "boolean", "description": "Replace a file already there. Default false."}
                }),
                &["path"],
            ),
        ),
        ToolSpec::edit(
            "export",
            "Export",
            "Write the plan to another format without changing which file it is: pdf (printable Gantt and table), xlsx (Excel workbook), xml (Microsoft Project XML) or mpp (Microsoft Project).",
            object(
                json!({
                    "path": path("Where to write."),
                    "format": {"type": "string", "enum": ["pdf", "xlsx", "xml", "mpp"]},
                    "overwrite": {"type": "boolean", "description": "Replace a file already there. Default false."}
                }),
                &["path", "format"],
            ),
        ),
        ToolSpec::edit(
            "open_file",
            "Open a file",
            "Open a plan in the application window, replacing the one shown: .aprj, Microsoft Project (.mpp, .xml), Primavera, or a spreadsheet. Refused while the open plan has unsaved changes unless discard_unsaved is true, which you should only pass when the user has agreed.",
            object(
                json!({
                    "path": path("The file to open."),
                    "discard_unsaved": {"type": "boolean", "description": "Throw away unsaved changes to the plan that is open now."}
                }),
                &["path"],
            ),
        )
        .destructive(),
        ToolSpec::edit(
            "new_project",
            "New project",
            "Start a new plan in the window, blank or from a template (see list_templates). Refused while the open plan has unsaved changes unless discard_unsaved is true, which you should only pass when the user has agreed.",
            object(
                json!({
                    "template": text("A template id from list_templates. Default blank."),
                    "discard_unsaved": {"type": "boolean", "description": "Throw away unsaved changes to the plan that is open now."}
                }),
                &[],
            ),
        )
        .destructive(),
    ];
    tools.extend(super::common());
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
