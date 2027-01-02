use maraton_core::MaratonCore;
use maraton_model::CancellationToken;
use maraton_verification::VerificationRule;
use std::collections::HashSet;
use std::env;
use std::fs;

#[tokio::main]
async fn main() {
    let project = env::args().nth(1).expect("project");
    let memory = env::args().nth(2).expect("memory");
    let goal = env::args().nth(3).expect("goal");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&memory).unwrap();
    let mut core = MaratonCore::open_with_roots(project.as_ref(), memory.as_ref()).expect("core");
    core.grant_session_tool("fs.write_file").expect("grant");
    let task_id = core.create_task(goal).expect("task");
    let digest = "3af3f3d89bca478bcc76131d78b36c75eb7c60a195acc880a940fe7ca050787a";
    core.set_task_verification_rules(
        &task_id,
        vec![VerificationRule::FileHash {
            relative_path: "live10.txt".into(),
            expected_sha256: digest.into(),
            expected_content: None,
        }],
    )
    .expect("verify");
    let permissions = HashSet::from(["observe".into(), "project".into()]);
    let task = core
        .run_task(&task_id, permissions, &CancellationToken::new())
        .await
        .expect("run");
    println!(
        "status={:?} error={:?} verified={}",
        task.status, task.error, task.verified_success
    );
    for (index, messages) in task.request_message_history.iter().enumerate() {
        println!("=== request {} messages={} ===", index + 1, messages.len());
        if let Some(last) = messages.last() {
            println!("last_role={} last_name={:?}", last.role, last.name);
            println!("last_content={}", last.content);
            for call in &last.tool_calls {
                println!(
                    "last_tool_call id={} name={} args={}",
                    call.call_id, call.tool_id, call.arguments
                );
            }
        }
        if index + 1 == task.request_message_history.len() {
            for message in messages {
                if message.role == "assistant" {
                    println!(
                        "assistant content={:?} calls={}",
                        message.content,
                        message.tool_calls.len()
                    );
                    for call in &message.tool_calls {
                        let content = call.arguments.get("content").and_then(|v| v.as_str());
                        println!(
                            "  call id={} tool={} preview={:?} content_bytes={:?}",
                            call.call_id,
                            call.tool_id,
                            call.arguments.get("preview"),
                            content.map(|text| text.as_bytes().to_vec())
                        );
                    }
                }
            }
        }
    }
    if let Ok(bytes) = fs::read(std::path::Path::new(&project).join("live10.txt")) {
        println!("file_bytes={:?}", bytes);
    }
}
