//! Health of the computer the backend runs on (the UGV computer): CPU, memory, temperatures,
//! disks, network, GPU. Sampled once a second; `GET /api/system` and WebSocket `{"type":"system"}`.

use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Components, Disks, Networks, Pid, ProcessesToUpdate, System};
use tokio::sync::broadcast;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Default, ToSchema)]
pub struct SystemStatus {
    /// Unix time of this sample, ms.
    pub ts_ms: u64,
    pub hostname: String,
    pub os: String,
    pub kernel: String,
    pub uptime_s: u64,
    pub cpu: CpuStatus,
    pub memory: MemoryStatus,
    /// Every temperature sensor found (hwmon + thermal zones), °C.
    pub temperatures: Vec<TempSensor>,
    /// Hottest sensor, °C (null = no sensor readable).
    pub max_temp_c: Option<f32>,
    pub disks: Vec<DiskStatus>,
    pub network: Vec<NetStatus>,
    pub gpu: Option<GpuStatus>,
    /// The backend process itself.
    pub backend: ProcessStatus,
}

#[derive(Debug, Clone, Serialize, Default, ToSchema)]
pub struct CpuStatus {
    pub model: String,
    pub cores: usize,
    /// Total load, % of all cores.
    pub usage_pct: f32,
    pub per_core_pct: Vec<f32>,
    pub freq_mhz: u64,
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
}

#[derive(Debug, Clone, Serialize, Default, ToSchema)]
pub struct MemoryStatus {
    pub total_mb: u64,
    pub used_mb: u64,
    pub available_mb: u64,
    pub used_pct: f32,
    pub swap_total_mb: u64,
    pub swap_used_mb: u64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TempSensor {
    pub label: String,
    pub temp_c: f32,
    pub critical_c: Option<f32>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DiskStatus {
    pub mount: String,
    pub fs: String,
    pub total_gb: f64,
    pub used_gb: f64,
    pub used_pct: f32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NetStatus {
    pub iface: String,
    /// Receive / transmit rate over the last second, kbit/s.
    pub rx_kbps: f64,
    pub tx_kbps: f64,
    pub rx_total_mb: f64,
    pub tx_total_mb: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GpuStatus {
    pub name: String,
    pub usage_pct: Option<f32>,
    pub temp_c: Option<f32>,
    pub mem_used_mb: Option<u64>,
    pub mem_total_mb: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default, ToSchema)]
pub struct ProcessStatus {
    pub pid: u32,
    pub cpu_pct: f32,
    pub memory_mb: u64,
}

pub struct SystemHub {
    last: Mutex<SystemStatus>,
    pub tx: broadcast::Sender<Arc<str>>,
}

impl SystemHub {
    pub fn new(tx: broadcast::Sender<Arc<str>>) -> Arc<Self> {
        Arc::new(Self { last: Mutex::new(SystemStatus::default()), tx })
    }

    pub fn snapshot(&self) -> SystemStatus {
        self.last.lock().unwrap().clone()
    }

    /// Samples forever on a blocking thread (sysinfo reads /proc and /sys synchronously).
    pub fn spawn(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("system-monitor".into())
            .spawn(move || me.run())
            .expect("spawn system monitor");
    }

    fn run(&self) {
        let mut sys = System::new();
        let mut disks = Disks::new_with_refreshed_list();
        let mut nets = Networks::new_with_refreshed_list();
        let mut comps = Components::new_with_refreshed_list();
        let pid = Pid::from_u32(std::process::id());
        let cpu_model = {
            sys.refresh_cpu_all();
            sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default()
        };
        let mut gpu_at = Instant::now() - Duration::from_secs(10);
        let mut gpu: Option<GpuStatus> = None;
        let mut tick: u64 = 0;
        let mut last = Instant::now();
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let dt = last.elapsed().as_secs_f64().max(0.001);
            last = Instant::now();
            tick += 1;

            sys.refresh_cpu_usage();
            sys.refresh_memory();
            sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
            nets.refresh(true);
            comps.refresh(true);
            if tick % 10 == 1 {
                disks.refresh(true);
            }
            if gpu_at.elapsed() > Duration::from_secs(3) {
                gpu_at = Instant::now();
                gpu = read_gpu();
            }

            let la = System::load_average();
            let cpus = sys.cpus();
            let cpu = CpuStatus {
                model: cpu_model.clone(),
                cores: cpus.len(),
                usage_pct: round1(sys.global_cpu_usage()),
                per_core_pct: cpus.iter().map(|c| round1(c.cpu_usage())).collect(),
                freq_mhz: cpus.first().map(|c| c.frequency()).unwrap_or(0),
                load_1m: la.one,
                load_5m: la.five,
                load_15m: la.fifteen,
            };
            let mb = |b: u64| b / (1024 * 1024);
            let memory = MemoryStatus {
                total_mb: mb(sys.total_memory()),
                used_mb: mb(sys.used_memory()),
                available_mb: mb(sys.available_memory()),
                used_pct: if sys.total_memory() > 0 { round1(sys.used_memory() as f32 * 100.0 / sys.total_memory() as f32) } else { 0.0 },
                swap_total_mb: mb(sys.total_swap()),
                swap_used_mb: mb(sys.used_swap()),
            };

            let mut temperatures: Vec<TempSensor> = comps
                .iter()
                .filter_map(|c| {
                    let t = c.temperature()?;
                    (t.is_finite() && t > -40.0 && t < 150.0).then(|| TempSensor { label: c.label().to_string(), temp_c: round1(t), critical_c: c.critical() })
                })
                .collect();
            for z in thermal_zones() {
                if !temperatures.iter().any(|t| t.label == z.label) {
                    temperatures.push(z);
                }
            }
            if let Some(g) = gpu.as_ref().and_then(|g| g.temp_c.map(|t| (g.name.clone(), t))) {
                temperatures.push(TempSensor { label: format!("GPU {}", g.0), temp_c: g.1, critical_c: None });
            }
            let max_temp_c = temperatures.iter().map(|t| t.temp_c).fold(None, |m: Option<f32>, t| Some(m.map_or(t, |m| m.max(t))));

            let disks_v: Vec<DiskStatus> = disks
                .iter()
                .filter(|d| {
                    let fs = d.file_system().to_string_lossy();
                    !matches!(fs.as_ref(), "squashfs" | "tmpfs" | "overlay") && d.total_space() > 0
                })
                .map(|d| {
                    let total = d.total_space() as f64 / 1e9;
                    let used = (d.total_space() - d.available_space()) as f64 / 1e9;
                    DiskStatus {
                        mount: d.mount_point().to_string_lossy().into_owned(),
                        fs: d.file_system().to_string_lossy().into_owned(),
                        total_gb: round2(total),
                        used_gb: round2(used),
                        used_pct: if total > 0.0 { round1((used * 100.0 / total) as f32) } else { 0.0 },
                    }
                })
                .collect();

            let mut network: Vec<NetStatus> = nets
                .iter()
                .filter(|(n, _)| !n.starts_with("lo") && !n.starts_with("docker") && !n.starts_with("veth") && !n.starts_with("br-"))
                .map(|(n, d)| NetStatus {
                    iface: n.clone(),
                    rx_kbps: round1((d.received() as f64 * 8.0 / 1000.0 / dt) as f32) as f64,
                    tx_kbps: round1((d.transmitted() as f64 * 8.0 / 1000.0 / dt) as f32) as f64,
                    rx_total_mb: round2(d.total_received() as f64 / 1e6),
                    tx_total_mb: round2(d.total_transmitted() as f64 / 1e6),
                })
                .collect();
            network.sort_by(|a, b| a.iface.cmp(&b.iface));

            let backend = sys
                .process(pid)
                .map(|p| ProcessStatus { pid: pid.as_u32(), cpu_pct: round1(p.cpu_usage()), memory_mb: p.memory() / (1024 * 1024) })
                .unwrap_or_default();

            let st = SystemStatus {
                ts_ms: crate::video::now_ms(),
                hostname: System::host_name().unwrap_or_default(),
                os: System::long_os_version().unwrap_or_default(),
                kernel: System::kernel_version().unwrap_or_default(),
                uptime_s: System::uptime(),
                cpu,
                memory,
                temperatures,
                max_temp_c,
                disks: disks_v,
                network,
                gpu: gpu.clone(),
                backend,
            };
            let msg = serde_json::json!({"type": "system", "data": &st}).to_string();
            *self.last.lock().unwrap() = st;
            let _ = self.tx.send(msg.into());
        }
    }
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// /sys/class/thermal zones (SoC sensors on Jetson / ARM boards that hwmon does not list).
fn thermal_zones() -> Vec<TempSensor> {
    let Ok(rd) = std::fs::read_dir("/sys/class/thermal") else { return vec![] };
    let mut v = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        let p = e.path();
        let label = std::fs::read_to_string(p.join("type")).map(|s| s.trim().to_string()).unwrap_or(name);
        if let Some(t) = std::fs::read_to_string(p.join("temp")).ok().and_then(|s| s.trim().parse::<f32>().ok()) {
            let c = t / 1000.0;
            if c > -40.0 && c < 150.0 {
                v.push(TempSensor { label, temp_c: round1(c), critical_c: None });
            }
        }
    }
    v.sort_by(|a, b| a.label.cmp(&b.label));
    v
}

/// NVIDIA dGPU via nvidia-smi, or a Jetson iGPU via sysfs load. None if neither exists.
fn read_gpu() -> Option<GpuStatus> {
    if let Ok(out) = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=name,utilization.gpu,temperature.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            let f: Vec<&str> = s.lines().next()?.split(',').map(|x| x.trim()).collect();
            if f.len() >= 5 {
                return Some(GpuStatus {
                    name: f[0].to_string(),
                    usage_pct: f[1].parse().ok(),
                    temp_c: f[2].parse().ok(),
                    mem_used_mb: f[3].parse().ok(),
                    mem_total_mb: f[4].parse().ok(),
                });
            }
        }
    }
    for p in ["/sys/devices/gpu.0/load", "/sys/devices/platform/gpu.0/load", "/sys/devices/platform/17000000.gpu/load"] {
        if let Some(l) = std::fs::read_to_string(p).ok().and_then(|s| s.trim().parse::<f32>().ok()) {
            return Some(GpuStatus { name: "Jetson iGPU".into(), usage_pct: Some(l / 10.0), temp_c: None, mem_used_mb: None, mem_total_mb: None });
        }
    }
    None
}
