use maraton_core::MaratonCore;
use std::collections::HashSet;
use std::fs;

fn main() {
    let root = std::env::temp_dir().join("maraton-dump-tools");
    let _ = fs::create_dir_all(root.join("memory"));
    let mut core = MaratonCore::open_with_roots(&root, &root.join("memory")).expect("core");
    core.grant_session_tool("fs.write_file").expect("grant");
    let tools = core.model_tool_catalog(HashSet::from(["observe".into(), "project".into()]));
    println!("{}", serde_json::to_string(&tools).expect("json"));
    eprintln!("count={}", tools.len());
}
