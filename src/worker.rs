//! DDC/CI worker thread. It owns the physical monitor handle, reads its VCP features and
//! coalesces slider writes so only the latest value of each feature reaches the monitor.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

use rune::AppHandle;

use crate::ddc::{Monitor, Reading};
use crate::ui::App;

pub const FEATURE_COUNT: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    Brightness,
    Contrast,
    Volume,
    Red,
    Green,
    Blue,
}

impl Feature {
    pub const ALL: [Feature; FEATURE_COUNT] = [
        Feature::Brightness,
        Feature::Contrast,
        Feature::Volume,
        Feature::Red,
        Feature::Green,
        Feature::Blue,
    ];

    pub const fn vcp(self) -> u32 {
        match self {
            Feature::Brightness => crate::ddc::BRIGHTNESS,
            Feature::Contrast => crate::ddc::CONTRAST,
            Feature::Volume => crate::ddc::VOLUME,
            Feature::Red => crate::ddc::RED_GAIN,
            Feature::Green => crate::ddc::GREEN_GAIN,
            Feature::Blue => crate::ddc::BLUE_GAIN,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Feature::Brightness => "Brightness",
            Feature::Contrast => "Contrast",
            Feature::Volume => "Volume",
            Feature::Red => "Red",
            Feature::Green => "Green",
            Feature::Blue => "Blue",
        }
    }
}

#[derive(Debug)]
pub enum WorkerCmd {
    Set { index: usize, value: u32 },
    Refresh,
}

#[derive(Clone, Debug, Default)]
pub struct MonitorInfo {
    pub name: String,
    pub hwid: String,
    pub device: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug)]
pub enum WorkerEvent {
    Snapshot {
        info: MonitorInfo,
        values: [Option<Reading>; FEATURE_COUNT],
    },
    Disconnected {
        message: String,
    },
    WriteSucceeded {
        index: usize,
        value: u32,
    },
    WriteFailed {
        index: usize,
        message: String,
    },
}

/// Starts the DDC worker and returns the command channel used by the UI and hotkeys.
pub fn spawn(app: AppHandle<App>) -> Sender<WorkerCmd> {
    let (tx, rx) = mpsc::channel();
    let fail_app = app.clone();
    let spawned = thread::Builder::new()
        .name("backlight-ddc".into())
        .spawn(move || worker_loop(app, rx));
    if let Err(err) = spawned {
        fail_app.update(move |s, _| {
            s.on_worker_event(WorkerEvent::Disconnected {
                message: format!("could not start DDC worker: {err}"),
            });
        });
    }
    tx
}

fn emit(app: &AppHandle<App>, event: WorkerEvent) {
    app.update(move |s, _| s.on_worker_event(event));
}

fn info_of(mon: &Monitor) -> MonitorInfo {
    MonitorInfo {
        name: mon.display_name(),
        hwid: mon.hwid.clone(),
        device: mon.device.clone(),
        width: mon.width,
        height: mon.height,
    }
}

fn read_snapshot(mon: &Monitor) -> Result<[Option<Reading>; FEATURE_COUNT], String> {
    let mut values = [None; FEATURE_COUNT];
    let mut answered = 0usize;
    for (i, feature) in Feature::ALL.into_iter().enumerate() {
        if let Ok(reading) = mon.read(feature.vcp()) {
            values[i] = Some(reading);
            answered += 1;
        }
    }
    if answered == 0 {
        Err("The monitor did not answer any DDC/CI query.".into())
    } else {
        Ok(values)
    }
}

fn open_and_read() -> Result<(Monitor, [Option<Reading>; FEATURE_COUNT]), String> {
    let mon = Monitor::open().map_err(|e| e.to_string())?;
    let values = read_snapshot(&mon)?;
    Ok((mon, values))
}

fn enqueue(cmd: WorkerCmd, pending: &mut [Option<u32>; FEATURE_COUNT], refresh: &mut bool) {
    match cmd {
        WorkerCmd::Set { index, value } => {
            if index < FEATURE_COUNT {
                pending[index] = Some(value);
            }
        }
        WorkerCmd::Refresh => *refresh = true,
    }
}

fn worker_loop(app: AppHandle<App>, rx: Receiver<WorkerCmd>) {
    let mut mon: Option<Monitor> = None;
    let mut info = MonitorInfo::default();
    let mut available = [false; FEATURE_COUNT];
    let mut maxima = [100u32; FEATURE_COUNT];
    let mut last_disconnect: Option<String> = None;

    loop {
        if mon.is_none() {
            match open_and_read() {
                Ok((opened, values)) => {
                    info = info_of(&opened);
                    for i in 0..FEATURE_COUNT {
                        match values[i] {
                            Some(reading) => {
                                available[i] = true;
                                maxima[i] = reading.max.max(1);
                            }
                            None => available[i] = false,
                        }
                    }
                    last_disconnect = None;
                    emit(&app, WorkerEvent::Snapshot { info: info.clone(), values });
                    mon = Some(opened);
                }
                Err(message) => {
                    let duplicate = last_disconnect.as_deref() == Some(message.as_str());
                    if duplicate {
                        // Keep the cached error out of the UI event stream but still tell the
                        // worker whether the app is still alive.
                    } else {
                        last_disconnect = Some(message.clone());
                        emit(&app, WorkerEvent::Disconnected { message });
                    }
                    match rx.recv_timeout(Duration::from_secs(3)) {
                        Ok(WorkerCmd::Refresh) | Ok(WorkerCmd::Set { .. }) | Err(RecvTimeoutError::Timeout) => {
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            }
        }

        let Ok(first) = rx.recv() else {
            break;
        };
        let mut pending = [None; FEATURE_COUNT];
        let mut refresh = false;
        enqueue(first, &mut pending, &mut refresh);
        while !refresh {
            match rx.try_recv() {
                Ok(cmd) => enqueue(cmd, &mut pending, &mut refresh),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        let Some(active) = mon.as_ref() else {
            continue;
        };

        if refresh {
            match read_snapshot(active) {
                Ok(values) => {
                    for i in 0..FEATURE_COUNT {
                        match values[i] {
                            Some(reading) => {
                                available[i] = true;
                                maxima[i] = reading.max.max(1);
                            }
                            None => available[i] = false,
                        }
                    }
                    last_disconnect = None;
                    emit(&app, WorkerEvent::Snapshot { info: info.clone(), values });
                }
                Err(message) => {
                    last_disconnect = Some(message.clone());
                    emit(&app, WorkerEvent::Disconnected { message });
                    mon = None;
                }
            }
            continue;
        }

        let mut failure: Option<String> = None;
        for i in 0..FEATURE_COUNT {
            let Some(value) = pending[i] else {
                continue;
            };
            if !available[i] {
                continue;
            }
            let value = value.min(maxima[i]);
            match active.write(Feature::ALL[i].vcp(), value) {
                Ok(()) => emit(&app, WorkerEvent::WriteSucceeded { index: i, value }),
                Err(err) => {
                    let message = err.to_string();
                    failure = Some(message.clone());
                    emit(&app, WorkerEvent::WriteFailed { index: i, message });
                }
            }
        }

        if let Some(message) = failure {
            // A refused write usually means the display went to sleep or was switched away.
            // Verify with a read before deciding whether to reconnect.
            if read_snapshot(active).is_err() {
                last_disconnect = Some(message.clone());
                emit(&app, WorkerEvent::Disconnected { message });
                mon = None;
            }
        }
    }
}
