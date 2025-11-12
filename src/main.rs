use anyhow::Result;
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui_plot::{Line, Plot, PlotPoints};
use eframe::{egui, App};
use regex::Regex;
use serialport::{SerialPort, SerialPortType};
use std::{
    collections::VecDeque,
    io::Write,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions::default();
    eframe::run_native(
        "Pico 2W Delay Monitor", 
        native_options,
        Box::new(|_cc| {
            Ok(Box::new(DelayApp::new()) as Box<dyn eframe::App>)
        }),
    )
}

struct DelayApp {
    series: VecDeque<(f64, f64)>,
    t0: Instant,

    input_ms: String,
    status: String,

    rx_vals: Receiver<u32>,
    tx_cmds: Sender<u32>,

    port_name: Arc<Mutex<Option<String>>>,
}

impl DelayApp {
    fn new() -> Self {
        let (tx_vals, rx_vals) = unbounded::<u32>();
        let (tx_cmds, rx_cmds) = unbounded::<u32>();
        let port_name = Arc::new(Mutex::new(None));

        spawn_io(tx_vals.clone(), rx_cmds, port_name.clone());

        Self {
            series: VecDeque::with_capacity(120),
            t0: Instant::now(),
            input_ms: "250".to_string(),
            status: "Connecting...".to_string(),
            rx_vals,
            tx_cmds,
            port_name,
        }
    }
}

impl App for DelayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        for v in self.rx_vals.try_iter() {
            let t = self.t0.elapsed().as_secs_f64();
            self.series.push_back((t, v as f64));

            while let Some(&(t0, _)) = self.series.front() {
                if t - t0 > 60.0 {
                    self.series.pop_front();
                } else {
                    break;
                }
            }
        }

        let port_label = {
            let lock = self.port_name.lock().unwrap();
            lock.clone()
        };
        self.status = match port_label {
            Some(name) => format!("Connected: {}", name),
            None => "Connecting...".into(),
        };

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Pico 2W Delay Monitor");

            ui.label(&self.status);
            Plot::new("delay_plot")
                .height(240.0)
                .allow_scroll(false)
                .allow_zoom(false)
                .show(ui, |plot_ui| {
                    let points: PlotPoints = self
                        .series
                        .iter()
                        .map(|(t, y)| [*t, *y])
                        .collect::<Vec<_>>()
                        .into();
                    let line = Line::new("line_delay", points).name("delay (ms)");
                    plot_ui.line(line);
                });
            
            ui.separator();

            ui.horizontal(|ui| {
                ui.label("Set delay (ms):");
                let resp = ui.text_edit_singleline(&mut self.input_ms);
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    send_input(&self.input_ms, &self.tx_cmds);
                }
                if ui.button("Send").clicked() {
                    send_input(&self.input_ms, &self.tx_cmds);
                }
            });

            ui.add_space(4.0);
            ui.small("Tip: Picoは数字+改行を受け取るとdelay(ms)を更新します。");
        });

        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

fn send_input(input_ms: &str, tx_cmds: &Sender<u32>) {
    if let Ok(v) = input_ms.trim().parse::<u32>() {
        let v = v.max(10).min(10_000);
        let _ = tx_cmds.send(v);
    }
}

fn autodetect_port() -> Option<String> {
    let ports = serialport::available_ports().ok()?;
    // Default for RP series
    const VID_RP: u16 = 0x2e8a;
    const PID_EXAMPLE: u16 = 0x000a;

    for p in &ports {
        if let SerialPortType::UsbPort(info) = &p.port_type {
            if info.vid == VID_RP && info.pid == PID_EXAMPLE {
                return Some(p.port_name.clone());
            }
        }
    }
    None
}

fn open_port(name: &str) -> Result<Box<dyn SerialPort>> {
    let mut port = serialport::new(name, 115200)
        .timeout(Duration::from_millis(50))
        .open()?;
    let _ = port.write_data_terminal_ready(true);
    let _ = port.write_request_to_send(true);
    Ok(port)
}

fn spawn_io(
    tx_vals: Sender<u32>,
    rx_cmds: Receiver<u32>,
    port_name: Arc<Mutex<Option<String>>>,
) {
    thread::spawn(move || {
        let re_num = Regex::new(r"(\d{1,10})").unwrap();

        let mut line_buf = Vec::<u8>::with_capacity(128);

        loop {
            let name = loop {
                if let Some(n) = autodetect_port() { break n; }
                {
                    let mut lock = port_name.lock().unwrap();
                    *lock = None;
                }
                thread::sleep(Duration::from_millis(400));
            };
            
            match open_port(&name) {
                Ok(mut port) => {
                    {
                        let mut lock = port_name.lock().unwrap();
                        *lock = Some(name.clone());
                    }

                    line_buf.clear();

                    let mut out_buf = String::with_capacity(16);

                    loop {
                        let mut one = [0u8; 1];
                        match port.read(&mut one) {
                            Ok(1) => {
                                let b = one[0];
                                if b == b'\n' || b == b'\r' {
                                    if !line_buf.is_empty() {
                                        if let Ok(s) = core::str::from_utf8(&line_buf) {
                                            if let Some(cap) = re_num.captures(s) {
                                                if let Some(m) = cap.get(1) {
                                                    if let Ok(v) = m.as_str().parse::<u32>() {
                                                        let _ = tx_vals.send(v);
                                                    }
                                                }
                                            }
                                        }
                                        line_buf.clear();
                                    }
                                } else {
                                    if line_buf.len() < 120 {
                                        line_buf.push(b);
                                    } else {
                                        line_buf.clear();
                                    }
                                }
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {},
                            Err(_) => break,
                            _ => {}
                        }

                        while let Ok(v) = rx_cmds.try_recv() {
                            out_buf.clear();
                            use core::fmt::Write as _;
                            let _ = core::write!(&mut out_buf, "{}\r\n", v);

                            let bytes = out_buf.as_bytes();
                            let mut off = 0;
                            const CHUNK: usize = 8;
                            while off < bytes.len() {
                                let end = (off + CHUNK).min(bytes.len());
                                match port.write(&bytes[off..end]) {
                                    Ok(n) if n > 0 => off += n,
                                    Ok(_) => { break; }
                                    Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => { break; }
                                    Err(_) => { break; }
                                }
                            }
                        }

                        thread::sleep(Duration::from_millis(2));
                    }

                    {
                        let mut lock = port_name.lock().unwrap();
                        *lock = None;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
                Err(_) => {
                    {
                        let mut lock = port_name.lock().unwrap();
                        *lock = None;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
            }
        }
    });
}