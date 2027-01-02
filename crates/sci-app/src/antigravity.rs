//! What Google Antigravity sends to a hook and wants back. Its own words are
//! turned into those of the other clients, and the answer the other way.
use serde_json::{json, Value};
use std::path::Path;

/// The call as the other clients write it; nothing for the moments sci has no use for.
pub fn read(root: &Path, call: &Value) -> Option<Value> {
    let session = &call["conversationId"];
    match call["hookEventName"].as_str()? {
        // Before each call of the model: the first one follows the request.
        "PreInvocation" if call["invocationNum"] == 0 => Some(json!({"session_id": session, "prompt": call["lastUserInput"].as_str()?})),
        "PreToolUse" => {
            let args = &call["toolCall"]["args"];
            let path = args["Path"].as_str()?;
            let edit = |e: &Value| json!({"old_string": e["Target"], "new_string": e["Replacement"]});
            let input = match call["toolCall"]["name"].as_str()? {
                "write_file" => {
                    let there = if args["Append"] == true { std::fs::read_to_string(root.join(path)).unwrap_or_default() } else { String::new() };
                    json!({"file_path": path, "content": there + args["Content"].as_str()?})
                }
                "edit_file" => {
                    let edits: Vec<Value> = args["Edits"].as_array().map_or_else(|| vec![edit(args)], |all| all.iter().map(edit).collect());
                    json!({"file_path": path, "edits": edits})
                }
                _ => return None,
            };
            Some(json!({"session_id": session, "tool_input": input}))
        }
        // Stopped by the user, by a limit or by an error: not a turn that ends.
        "Stop" if call["terminationReason"] == "NO_TOOL_CALL" => {
            Some(json!({"session_id": session, "hook_event_name": "Stop", "stop_hook_active": call["continuationActive"] == true}))
        }
        _ => None,
    }
}

/// Its answer to the same call. A write that goes on cannot carry a note.
pub fn answer(said: &Value) -> Option<Value> {
    if said["decision"] == "block" {
        return Some(json!({"decision": "continue", "reason": said["reason"]}));
    }
    let said = &said["hookSpecificOutput"];
    if said["permissionDecision"] == "deny" {
        return Some(json!({"decision": "deny", "reason": said["permissionDecisionReason"]}));
    }
    let text = (said["hookEventName"] == "UserPromptSubmit").then(|| said["additionalContext"].as_str()).flatten()?;
    Some(json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]}))
}

#[cfg(test)]
mod tests {
    use super::{answer, read};
    use serde_json::json;
    use std::path::Path;

    /// As `agy` 1.6.4 sends them; the end of a turn, as the documentation of 1.6.5 says it.
    #[test]
    fn calls_and_answers_are_turned_both_ways() {
        let root = Path::new("/nowhere");
        let asked = |n: u32| json!({"conversationId": "c", "hookEventName": "PreInvocation", "invocationNum": n, "lastUserInput": "write a parser"});
        assert_eq!(read(root, &asked(0)), Some(json!({"session_id": "c", "prompt": "write a parser"})));
        assert_eq!(read(root, &asked(1)), None);
        let tool = |name: &str, args| json!({"conversationId": "c", "hookEventName": "PreToolUse", "toolCall": {"name": name, "args": args}});
        let written = read(root, &tool("write_file", json!({"Path": "/nowhere/a.py", "Content": "x = 1\n"}))).unwrap();
        assert_eq!(written["tool_input"], json!({"file_path": "/nowhere/a.py", "content": "x = 1\n"}));
        let one = read(root, &tool("edit_file", json!({"Path": "a.py", "Target": "1", "Replacement": "2"}))).unwrap();
        let many = read(root, &tool("edit_file", json!({"Path": "a.py", "Edits": [{"Target": "1", "Replacement": "2"}]}))).unwrap();
        assert_eq!(one["tool_input"]["edits"], json!([{"old_string": "1", "new_string": "2"}]));
        assert_eq!(one, many);
        assert_eq!(read(root, &tool("run_command", json!({"Path": "a"}))), None);
        let said = |more| json!({"hookSpecificOutput": more});
        assert_eq!(answer(&said(json!({"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "why"}))), Some(json!({"decision": "deny", "reason": "why"})));
        assert_eq!(answer(&said(json!({"hookEventName": "PreToolUse", "additionalContext": "note"}))), None);
        let stop = |why: &str, again: bool| read(root, &json!({"conversationId": "c", "hookEventName": "Stop", "terminationReason": why, "continuationActive": again}));
        assert_eq!(stop("NO_TOOL_CALL", false), Some(json!({"session_id": "c", "hook_event_name": "Stop", "stop_hook_active": false})));
        assert_eq!(stop("NO_TOOL_CALL", true).unwrap()["stop_hook_active"], true);
        assert_eq!(stop("USER_CANCELED", false), None);
        assert_eq!(answer(&json!({"decision": "block", "reason": "twice"})), Some(json!({"decision": "continue", "reason": "twice"})));
        let list = answer(&said(json!({"hookEventName": "UserPromptSubmit", "additionalContext": "list"}))).unwrap();
        assert_eq!(list["injectSteps"][0]["systemMessage"]["systemMessage"], "list");
    }
}
