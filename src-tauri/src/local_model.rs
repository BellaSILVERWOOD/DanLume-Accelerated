use std::fs::File;
use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject,
    JobObjectExtendedLimitInformation, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Engine { Llamacpp, Sglang }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    engine: Engine,
    model: PathBuf,
    bin_dir: PathBuf,
    port: u16,
    context: u32,
    gpu_layers: u16,
}

impl Config {
    fn command(&self) -> Result<Command, String> {
        if self.port == 0 || self.context == 0 {
            return Err("端口和上下文长度必须大于零".into());
        }
        let gguf = self.model.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"));
        let binary = match self.engine {
            Engine::Llamacpp if self.model.is_absolute() && self.model.is_file() && gguf => "llama-server.exe",
            Engine::Sglang if self.model.is_absolute() && self.model.is_dir() => "python.exe",
            Engine::Llamacpp => return Err("请填写已下载的 GGUF 模型文件路径".into()),
            Engine::Sglang => return Err("请填写已下载的 SGLang 模型目录".into()),
        };
        let executable = if self.bin_dir.as_os_str().is_empty() {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(binary))
                .find(|path| path.is_file())
        } else {
            let path = self.bin_dir.join(binary);
            (path.is_absolute() && path.is_file()).then_some(path)
        }.ok_or_else(|| format!("找不到 {binary}，请填写它所在的目录"))?;
        let mut command = Command::new(executable);
        match self.engine {
            Engine::Llamacpp => {
                command.arg("-m").arg(&self.model).arg("-c").arg(self.context.to_string())
                    .arg("-ngl").arg(self.gpu_layers.to_string());
            }
            Engine::Sglang => {
                command.args(["-I", "-m", "sglang.launch_server", "--model-path"]).arg(&self.model)
                    .arg("--context-length").arg(self.context.to_string());
            }
        }
        command.args(["--host", "127.0.0.1", "--port"]).arg(self.port.to_string());
        Ok(command)
    }
}

struct Running {
    // Closing the job also terminates worker processes spawned by SGLang.
    job: OwnedHandle,
    child: Child,
    port: u16,
}

impl Running {
    fn launch(mut command: Command, port: u16, log_path: &Path) -> Result<Self, String> {
        let log = File::create(log_path).map_err(|e| e.to_string())?;
        let err_log = log.try_clone().map_err(|e| e.to_string())?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // The job handle has exactly one owner. It closes on errors, explicit stop and process exit.
        let job = unsafe {
            let handle = CreateJobObjectW(None, None).map_err(|e| e.to_string())?;
            let owner = OwnedHandle::from_raw_handle(handle.0);
            SetInformationJobObject(handle, JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32).map_err(|e| e.to_string())?;
            owner
        };
        let mut child = command.creation_flags(0x08000000).stdin(Stdio::null())
            .stdout(log).stderr(err_log).spawn().map_err(|e| format!("启动失败：{e}"))?;
        if let Err(err) = unsafe { AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle())) } {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("无法管理本地模型进程：{err}"));
        }
        Ok(Self { child, job, port })
    }

    fn stop(mut self) -> Result<(), String> {
        drop(self.job);
        self.child.wait().map(|_| ()).map_err(|e| e.to_string())
    }
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn model_id(value: &serde_json::Value) -> Option<&str> {
    value["data"].as_array()?.iter()
        .filter_map(|row| row["id"].as_str())
        .map(str::trim).find(|id| !id.is_empty())
}

#[derive(Serialize)]
struct Status {
    running: bool,
    base_url: String,
    model: Option<String>,
}

fn log_path() -> PathBuf { crate::paths::data_dir().join("llm").join("server.log") }

fn probe_model(base_url: &str) -> Option<String> {
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0)
        .timeout(Duration::from_secs(1)).build();
    let response = agent.get(&format!("{base_url}/models")).call().ok()?;
    if response.status() != 200 { return None; }
    let body = response.into_json::<serde_json::Value>().ok()?;
    model_id(&body).map(str::to_owned)
}

fn inspect() -> Result<Status, String> {
    let mut lock = RUNNING.lock().map_err(|e| e.to_string())?;
    let Some(run) = lock.as_mut() else {
        return Ok(Status { running: false, base_url: String::new(), model: None });
    };
    if let Some(code) = run.child.try_wait().map_err(|e| e.to_string())? {
        lock.take();
        return Err(format!("模型进程已退出（{code}）。日志位于 {}", log_path().display()));
    }
    let base_url = format!("http://127.0.0.1:{}/v1", run.port);
    let model = probe_model(&base_url);
    Ok(Status { running: true, base_url, model })
}

#[tauri::command]
async fn status() -> Result<Status, String> {
    tauri::async_runtime::spawn_blocking(inspect).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn start(config: Config) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut lock = RUNNING.lock().map_err(|e| e.to_string())?;
        if let Some(run) = lock.as_mut() {
            if run.child.try_wait().map_err(|e| e.to_string())?.is_none() {
                return Err("本地模型正在运行，请先停止再切换模型".to_string());
            }
            lock.take();
        }
        let command = config.command()?;
        let port_check = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
            .map_err(|e| format!("端口 {} 不可用：{e}", config.port))?;
        let path = log_path();
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        drop(port_check);
        *lock = Some(Running::launch(command, config.port, &path)?);
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn stop() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut lock = RUNNING.lock().map_err(|e| e.to_string())?;
        if let Some(run) = lock.take() { run.stop()?; }
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("local-model")
        .invoke_handler(tauri::generate_handler![#![plugin(local_model)] start, status, stop])
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_use_fixed_executables_and_keep_model_paths_in_one_argument() {
        let dir = std::env::temp_dir().join(format!("danlume-model-args-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("测试 & 模型.gguf");
        let llama = dir.join("llama-server.exe");
        let python = dir.join("python.exe");
        for file in [&model, &llama, &python] { std::fs::write(file, []).unwrap(); }
        let mut config = Config { engine: Engine::Llamacpp, model: model.clone(), bin_dir: dir.clone(),
            port: 8082, context: 2048, gpu_layers: 2 };
        let command = config.command().unwrap();
        assert_eq!(command.get_program(), llama.as_os_str());
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[1], model.as_os_str());
        assert_eq!(args[7], "127.0.0.1");
        config.engine = Engine::Sglang;
        assert!(config.command().is_err());
        config.model = dir.clone();
        let command = config.command().unwrap();
        assert_eq!(command.get_program(), python.as_os_str());
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args[2], "sglang.launch_server");
        assert_eq!(args[4], dir.as_os_str());
        for file in [&model, &llama, &python] { std::fs::remove_file(file).unwrap(); }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn managed_process_serves_models_and_releases_port_on_stop() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpStream;
        const PORT_VAR: &str = "DANLUME_TEST_MODEL_CHILD_PORT";
        if let Ok(port) = std::env::var(PORT_VAR) {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port.parse::<u16>().unwrap())).unwrap();
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            assert!(request.starts_with("GET /v1/models "));
            let body = r#"{"data":[{"id":"fixture-model"}]}"#;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "local_model::tests::managed_process_serves_models_and_releases_port_on_stop", "--test-threads=1"])
            .env(PORT_VAR, port.to_string());
        let log = std::env::temp_dir().join(format!("danlume-model-{}-{port}.log", std::process::id()));
        let base = format!("http://127.0.0.1:{port}/v1");
        drop(listener);
        let model = Running::launch(command, port, &log).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while probe_model(&base).as_deref() != Some("fixture-model") {
            assert!(std::time::Instant::now() < deadline, "本地测试服务未就绪");
            std::thread::sleep(Duration::from_millis(100));
        }
        model.stop().unwrap();
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        std::fs::remove_file(log).unwrap();
    }

    #[test]
    fn health_requires_a_nonempty_model_id() {
        assert_eq!(model_id(&serde_json::json!({"data":[{"id":"sample"}]})), Some("sample"));
        for payload in [
            serde_json::json!({"error":"loading"}),
            serde_json::json!({"data":[]}),
            serde_json::json!({"data":[{"id":"  "}]}),
        ] {
            assert_eq!(model_id(&payload), None);
        }
    }

    /// 用显式指定的测试运行时与模型跑一次本机推理，数据库只在内存中。
    #[test]
    #[ignore = "需指定 DANLUME_TEST_LLAMA_DIR 和 DANLUME_TEST_GGUF"]
    fn real_llama_inference_with_temporary_profile() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = Config {
            engine: Engine::Llamacpp,
            model: std::env::var_os("DANLUME_TEST_GGUF").unwrap().into(),
            bin_dir: std::env::var_os("DANLUME_TEST_LLAMA_DIR").unwrap().into(),
            port, context: 512, gpu_layers: 0,
        };
        let base = format!("http://127.0.0.1:{port}/v1");
        let log = std::env::temp_dir().join(format!("danlume-llama-{}-{port}.log", std::process::id()));
        drop(listener);
        let mut runtime = Running::launch(config.command().unwrap(), port, &log).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(45);
        let id = loop {
            if let Some(model) = probe_model(&base) { break model; }
            assert!(runtime.child.try_wait().unwrap().is_none(), "运行时退出，日志 {}", log.display());
            assert!(std::time::Instant::now() < deadline, "模型加载超时，日志 {}", log.display());
            std::thread::sleep(Duration::from_millis(200));
        };
        let store = crate::store::Store::open_at(Path::new(":memory:")).unwrap();
        crate::ai::save_profile(&store, 0, "本地模型", &base, &id).unwrap();
        let reply = crate::ai::chat(&store, &[serde_json::json!({"role":"user", "content":"Once upon a time"})], Some(0.0)).unwrap();
        assert!(!reply.trim().is_empty());
        println!("本机模型 {id} 返回 {} 个字符。", reply.chars().count());
        runtime.stop().unwrap();
        assert!(std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        std::fs::remove_file(log).unwrap();
    }
}
