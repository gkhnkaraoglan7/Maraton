use maraton_tools::{
    read_file_bytes, CancellationSupport, HandlerContext, HandlerError, ProjectScope, ToolGateway,
    ToolHandler,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn install_later_tools(
    gateway: &mut ToolGateway,
    project_root: &Path,
    memory_root: &Path,
) -> Result<(), String> {
    let scope = ProjectScope::new(project_root)?;
    let sandbox_root = memory_root.join("sandbox");
    fs::create_dir_all(&sandbox_root).map_err(|err| err.to_string())?;
    let jobs = Arc::new(JobStore::open(memory_root)?);

    register_observe(
        gateway,
        "analysis.inspect",
        "Dosya hash ve excerpt. Kaynak değişmez.",
        json!({
            "type": "object",
            "properties": {"path": {"type": "string", "minLength": 1}},
            "required": ["path"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "analysis.inspect",
        Arc::new(AnalysisHandler {
            scope: scope.clone(),
        }),
    );

    register_observe(
        gateway,
        "analysis.inventory",
        "Proje envanteri ve hash. Kaynak değişmez.",
        json!({"type": "object", "properties": {}, "additionalProperties": false}),
    )?;
    gateway.register_handler(
        "analysis.inventory",
        Arc::new(AnalysisInventoryHandler {
            project_root: project_root.to_path_buf(),
            scope: scope.clone(),
        }),
    );

    register_observe(
        gateway,
        "sandbox.prepare",
        "Dosyayı sandbox kopyasına alır.",
        json!({
            "type": "object",
            "properties": {"path": {"type": "string", "minLength": 1}},
            "required": ["path"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "sandbox.prepare",
        Arc::new(SandboxPrepareHandler {
            scope: scope.clone(),
            sandbox_root: sandbox_root.clone(),
        }),
    );

    register_observe(
        gateway,
        "sandbox.apply",
        "Sandbox kopyasını değiştirir. path proje dosyasıdır; content yazılacak metindir.",
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "content": {"type": "string"}
            },
            "required": ["path", "content"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "sandbox.apply",
        Arc::new(SandboxApplyHandler {
            sandbox_root: sandbox_root.clone(),
        }),
    );

    register_observe(
        gateway,
        "sandbox.rollback",
        "Sandbox kopyasını geri alır.",
        json!({
            "type": "object",
            "properties": {"path": {"type": "string", "minLength": 1}},
            "required": ["path"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "sandbox.rollback",
        Arc::new(SandboxRollbackHandler {
            scope: scope.clone(),
            sandbox_root: sandbox_root.clone(),
        }),
    );

    register_observe(
        gateway,
        "sandbox.test",
        "Sandbox kopyasını expected ile karşılaştırır.",
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "expected": {"type": "string", "minLength": 1}
            },
            "required": ["path", "expected"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "sandbox.test",
        Arc::new(SandboxTestHandler {
            scope: scope.clone(),
            sandbox_root: sandbox_root.clone(),
        }),
    );

    register_observe(
        gateway,
        "worker.enqueue",
        "Hedefi yalnızca kuyruğa ekler. İşi çalıştırmaz.",
        json!({
            "type": "object",
            "properties": {"goal": {"type": "string", "minLength": 1}},
            "required": ["goal"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "worker.enqueue",
        Arc::new(WorkerEnqueueHandler {
            jobs: Arc::clone(&jobs),
            kind: "worker",
        }),
    );

    register_observe(
        gateway,
        "worker.list",
        "Kalıcı iş kuyruğunu listeler.",
        json!({"type": "object", "properties": {}, "additionalProperties": false}),
    )?;
    gateway.register_handler(
        "worker.list",
        Arc::new(WorkerListHandler {
            jobs: Arc::clone(&jobs),
        }),
    );

    register_observe(
        gateway,
        "worker.run_next",
        "Sıradaki kuyruk işini dispatched yapar; işi çalıştırmaz.",
        json!({"type": "object", "properties": {}, "additionalProperties": false}),
    )?;
    gateway.register_handler(
        "worker.run_next",
        Arc::new(WorkerRunNextHandler {
            jobs: Arc::clone(&jobs),
        }),
    );

    register_observe(
        gateway,
        "agent.delegate",
        "İç delegasyon kaydı. Harici ajan yok.",
        json!({
            "type": "object",
            "properties": {"goal": {"type": "string", "minLength": 1}},
            "required": ["goal"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler("agent.delegate", Arc::new(DelegateHandler { jobs }));

    register_observe(
        gateway,
        "media.inspect",
        "Medya türü. vision_available=false olabilir.",
        json!({
            "type": "object",
            "properties": {"path": {"type": "string", "minLength": 1}},
            "required": ["path"],
            "additionalProperties": false
        }),
    )?;
    gateway.register_handler(
        "media.inspect",
        Arc::new(MediaHandler {
            scope: scope.clone(),
        }),
    );

    gateway.register_tool(
        "gui.click",
        "gui.click",
        "Masaüstü tıklaması. host_control kapalıdır.",
        json!({
            "type": "object",
            "properties": {
                "x": {"type": "integer"},
                "y": {"type": "integer"}
            },
            "required": ["x", "y"],
            "additionalProperties": false
        }),
        json!({"type": "object", "additionalProperties": true}),
        vec!["observe".into()],
        "host_control",
        5.0,
        "none",
        "non_idempotent",
        true,
    )?;
    gateway.register_handler("gui.click", Arc::new(GuiClickHandler));
    Ok(())
}

fn register_observe(
    gateway: &mut ToolGateway,
    tool_id: &str,
    description: &str,
    input: Value,
) -> Result<(), String> {
    gateway.register_tool(
        tool_id,
        tool_id,
        description,
        input,
        json!({"type": "object", "additionalProperties": true}),
        vec!["observe".into()],
        "observation",
        5.0,
        "none",
        "conditional",
        true,
    )?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JobRecord {
    job_id: String,
    kind: String,
    goal: String,
    status: String,
}

#[derive(Default, Serialize, Deserialize)]
struct JobFile {
    jobs: Vec<JobRecord>,
}

struct JobStore {
    path: PathBuf,
    inner: Mutex<JobFile>,
}

impl JobStore {
    fn open(memory_root: &Path) -> Result<Self, String> {
        let index = memory_root.join("index");
        fs::create_dir_all(&index).map_err(|err| err.to_string())?;
        let path = index.join("worker_jobs.json");
        let file = if path.is_file() {
            serde_json::from_str(&fs::read_to_string(&path).map_err(|err| err.to_string())?)
                .map_err(|err| format!("worker kuyruğu okunamadı: {err}"))?
        } else {
            JobFile::default()
        };
        Ok(Self {
            path,
            inner: Mutex::new(file),
        })
    }

    fn enqueue(&self, kind: &str, goal: &str) -> Result<JobRecord, String> {
        let mut file = self.inner.lock().expect("job store");
        let job = JobRecord {
            job_id: format!(
                "job-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|item| item.as_nanos())
                    .unwrap_or(0)
            ),
            kind: kind.to_string(),
            goal: goal.to_string(),
            status: "queued".into(),
        };
        file.jobs.push(job.clone());
        fs::write(
            &self.path,
            serde_json::to_string_pretty(&*file).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        Ok(job)
    }

    fn list(&self) -> Vec<JobRecord> {
        self.inner.lock().expect("job store").jobs.clone()
    }

    fn dispatch_next(&self) -> Result<Option<JobRecord>, String> {
        let mut file = self.inner.lock().expect("job store");
        let Some(job) = file.jobs.iter_mut().find(|item| item.status == "queued") else {
            return Ok(None);
        };
        job.status = "dispatched".into();
        let dispatched = job.clone();
        fs::write(
            &self.path,
            serde_json::to_string_pretty(&*file).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        Ok(Some(dispatched))
    }

    fn take_next_for_worker(&self) -> Result<Option<JobRecord>, String> {
        let mut file = self.inner.lock().expect("job store");
        let Some(index) = file
            .jobs
            .iter()
            .position(|item| item.status == "queued")
            .or_else(|| {
                file.jobs
                    .iter()
                    .position(|item| item.status == "dispatched")
            })
        else {
            return Ok(None);
        };
        file.jobs[index].status = "dispatched".into();
        let taken = file.jobs[index].clone();
        fs::write(
            &self.path,
            serde_json::to_string_pretty(&*file).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        Ok(Some(taken))
    }

    fn set_status(&self, job_id: &str, status: &str) -> Result<(), String> {
        let mut file = self.inner.lock().expect("job store");
        let Some(job) = file.jobs.iter_mut().find(|item| item.job_id == job_id) else {
            return Err(format!("iş bulunamadı: {job_id}"));
        };
        job.status = status.to_string();
        fs::write(
            &self.path,
            serde_json::to_string_pretty(&*file).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        Ok(())
    }
}

pub fn take_next_queued_job(memory_root: &Path) -> Result<Option<(String, String)>, String> {
    let store = JobStore::open(memory_root)?;
    Ok(store
        .take_next_for_worker()?
        .map(|job| (job.job_id, job.goal)))
}

pub fn finish_worker_job(memory_root: &Path, job_id: &str, status: &str) -> Result<(), String> {
    JobStore::open(memory_root)?.set_status(job_id, status)
}

fn sandbox_paths(sandbox_root: &Path, relative: &str) -> Result<(PathBuf, PathBuf), HandlerError> {
    if relative.contains("..") || Path::new(relative).is_absolute() {
        return Err(HandlerError::Failed(
            "sandbox path traversal reddedildi".into(),
        ));
    }
    let current = sandbox_root.join(relative);
    let original = sandbox_root.join(format!("{relative}.orig"));
    if let Some(parent) = current.parent() {
        fs::create_dir_all(parent).map_err(|err| HandlerError::Failed(err.to_string()))?;
    }
    Ok((current, original))
}

fn read_project_file(scope: &ProjectScope, path: &str) -> Result<(String, Vec<u8>), HandlerError> {
    let (mut file, resolved, _) = scope.open_file(path).map_err(HandlerError::Failed)?;
    let bytes = read_file_bytes(&mut file, 256_000).map_err(HandlerError::Failed)?;
    Ok((resolved.to_string_lossy().into_owned(), bytes))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn required_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, HandlerError> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| HandlerError::Failed(format!("{key} zorunludur")))
}

fn inventory_files(project_root: &Path, scope: &ProjectScope) -> Result<Vec<Value>, HandlerError> {
    let mut files = Vec::new();
    walk_inventory(project_root, project_root, scope, 0, &mut files)?;
    Ok(files)
}

fn walk_inventory(
    project_root: &Path,
    current: &Path,
    scope: &ProjectScope,
    depth: usize,
    files: &mut Vec<Value>,
) -> Result<(), HandlerError> {
    if depth > 4 || files.len() >= 64 {
        return Ok(());
    }
    let entries = fs::read_dir(current).map_err(|err| HandlerError::Failed(err.to_string()))?;
    for entry in entries {
        if files.len() >= 64 {
            break;
        }
        let entry = entry.map_err(|err| HandlerError::Failed(err.to_string()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "execution" || name == "evidence" {
            continue;
        }
        let path = entry.path();
        let relative = path
            .strip_prefix(project_root)
            .map_err(|err| HandlerError::Failed(err.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        let meta = entry
            .metadata()
            .map_err(|err| HandlerError::Failed(err.to_string()))?;
        if meta.is_dir() {
            walk_inventory(project_root, &path, scope, depth + 1, files)?;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let (_, bytes) = read_project_file(scope, &relative)?;
        files.push(json!({
            "path": relative,
            "size": bytes.len(),
            "sha256": sha256_hex(&bytes)
        }));
    }
    Ok(())
}

struct AnalysisInventoryHandler {
    project_root: PathBuf,
    scope: ProjectScope,
}

#[async_trait::async_trait]
impl ToolHandler for AnalysisInventoryHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, _context: HandlerContext) -> Result<Value, HandlerError> {
        let files = inventory_files(&self.project_root, &self.scope)?;
        Ok(json!({
            "files": files,
            "count": files.len(),
            "source_mutated": false
        }))
    }
}

struct AnalysisHandler {
    scope: ProjectScope,
}

#[async_trait::async_trait]
impl ToolHandler for AnalysisHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let path = required_str(&context.arguments, "path")?;
        let (resolved, bytes) = read_project_file(&self.scope, path)?;
        let excerpt: String = String::from_utf8_lossy(&bytes).chars().take(400).collect();
        Ok(json!({
            "path": path,
            "resolved_path": resolved,
            "sha256": sha256_hex(&bytes),
            "size": bytes.len(),
            "excerpt": excerpt,
            "source_mutated": false
        }))
    }
}

struct SandboxPrepareHandler {
    scope: ProjectScope,
    sandbox_root: PathBuf,
}

#[async_trait::async_trait]
impl ToolHandler for SandboxPrepareHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let path = required_str(&context.arguments, "path")?;
        let (_, bytes) = read_project_file(&self.scope, path)?;
        let (current, original) = sandbox_paths(&self.sandbox_root, path)?;
        fs::write(&current, &bytes).map_err(|err| HandlerError::Failed(err.to_string()))?;
        fs::write(&original, &bytes).map_err(|err| HandlerError::Failed(err.to_string()))?;
        Ok(json!({
            "path": path,
            "prepared": true,
            "project_mutated": false
        }))
    }
}

struct SandboxApplyHandler {
    sandbox_root: PathBuf,
}

#[async_trait::async_trait]
impl ToolHandler for SandboxApplyHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let path = required_str(&context.arguments, "path")?;
        let content = context
            .arguments
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| HandlerError::Failed("content zorunludur".into()))?;
        let (current, original) = sandbox_paths(&self.sandbox_root, path)?;
        if !original.is_file() {
            return Err(HandlerError::Failed(
                "önce sandbox.prepare gerekir; path proje dosyasıdır".into(),
            ));
        }
        fs::write(&current, content).map_err(|err| HandlerError::Failed(err.to_string()))?;
        Ok(json!({
            "path": path,
            "content": content,
            "project_mutated": false
        }))
    }
}

struct SandboxRollbackHandler {
    scope: ProjectScope,
    sandbox_root: PathBuf,
}

#[async_trait::async_trait]
impl ToolHandler for SandboxRollbackHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let path = required_str(&context.arguments, "path")?;
        let (current, original) = sandbox_paths(&self.sandbox_root, path)?;
        if !original.is_file() {
            return Err(HandlerError::Failed("sandbox kopyası yok".into()));
        }
        let bytes = fs::read(&original).map_err(|err| HandlerError::Failed(err.to_string()))?;
        fs::write(&current, &bytes).map_err(|err| HandlerError::Failed(err.to_string()))?;
        let (_, project_bytes) = read_project_file(&self.scope, path)?;
        Ok(json!({
            "path": path,
            "content": String::from_utf8_lossy(&bytes),
            "project_unchanged": project_bytes == bytes,
            "project_mutated": false
        }))
    }
}

struct SandboxTestHandler {
    scope: ProjectScope,
    sandbox_root: PathBuf,
}

#[async_trait::async_trait]
impl ToolHandler for SandboxTestHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let path = required_str(&context.arguments, "path")?;
        let expected = required_str(&context.arguments, "expected")?;
        let (current, original) = sandbox_paths(&self.sandbox_root, path)?;
        if !original.is_file() || !current.is_file() {
            return Err(HandlerError::Failed("önce sandbox.prepare gerekir".into()));
        }
        let sandbox_bytes =
            fs::read(&current).map_err(|err| HandlerError::Failed(err.to_string()))?;
        let sandbox_text = String::from_utf8_lossy(&sandbox_bytes);
        let (_, project_bytes) = read_project_file(&self.scope, path)?;
        let original_bytes =
            fs::read(&original).map_err(|err| HandlerError::Failed(err.to_string()))?;
        Ok(json!({
            "path": path,
            "matched": sandbox_text.contains(expected),
            "sandbox_sha256": sha256_hex(&sandbox_bytes),
            "project_mutated": project_bytes != original_bytes,
            "project_unchanged": project_bytes == original_bytes,
            "source": "sandbox"
        }))
    }
}

struct WorkerRunNextHandler {
    jobs: Arc<JobStore>,
}

#[async_trait::async_trait]
impl ToolHandler for WorkerRunNextHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, _context: HandlerContext) -> Result<Value, HandlerError> {
        match self.jobs.dispatch_next().map_err(HandlerError::Failed)? {
            Some(job) => Ok(json!(job)),
            None => Ok(json!({"job_id": null, "status": "empty", "goal": null})),
        }
    }
}

struct WorkerEnqueueHandler {
    jobs: Arc<JobStore>,
    kind: &'static str,
}

#[async_trait::async_trait]
impl ToolHandler for WorkerEnqueueHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let goal = required_str(&context.arguments, "goal")?;
        let job = self
            .jobs
            .enqueue(self.kind, goal)
            .map_err(HandlerError::Failed)?;
        Ok(json!(job))
    }
}

struct WorkerListHandler {
    jobs: Arc<JobStore>,
}

#[async_trait::async_trait]
impl ToolHandler for WorkerListHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, _context: HandlerContext) -> Result<Value, HandlerError> {
        Ok(json!({ "jobs": self.jobs.list() }))
    }
}

struct DelegateHandler {
    jobs: Arc<JobStore>,
}

#[async_trait::async_trait]
impl ToolHandler for DelegateHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let goal = required_str(&context.arguments, "goal")?;
        let job = self
            .jobs
            .enqueue("delegate", goal)
            .map_err(HandlerError::Failed)?;
        Ok(json!({
            "job_id": job.job_id,
            "goal": job.goal,
            "status": job.status,
            "external_agents": "disabled",
            "executed_externally": false
        }))
    }
}

struct MediaHandler {
    scope: ProjectScope,
}

#[async_trait::async_trait]
impl ToolHandler for MediaHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Cooperative
    }

    async fn run(&self, context: HandlerContext) -> Result<Value, HandlerError> {
        let path = required_str(&context.arguments, "path")?;
        let (_, bytes) = read_project_file(&self.scope, path)?;
        let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "jpeg"
        } else if bytes.starts_with(b"RIFF") {
            "riff"
        } else {
            "unknown"
        };
        Ok(json!({
            "path": path,
            "kind": kind,
            "size": bytes.len(),
            "sha256": sha256_hex(&bytes),
            "vision_available": false,
            "understood": false
        }))
    }
}

struct GuiClickHandler;

#[async_trait::async_trait]
impl ToolHandler for GuiClickHandler {
    fn cancellation_support(&self) -> CancellationSupport {
        CancellationSupport::Uncancellable
    }

    async fn run(&self, _context: HandlerContext) -> Result<Value, HandlerError> {
        Err(HandlerError::Failed("host_control_disabled".into()))
    }
}
