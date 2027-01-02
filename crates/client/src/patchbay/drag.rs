//! Dragging in the patch bay (D101, Q314), in its Pane and in the devices popup: the plug to another socket, and a
//! volume bar. A plain click does what it did: the row plays there; on the playing device it says so.

use super::in_dots;
use crate::app::{App, Hit, Modal};
use crate::gesture::Gesture;
use crate::scrub::{Bar, Scrub};
use ratatui::crossterm::event::MouseEvent;
use std::time::{Duration, Instant};

/// While a bar is dragged, a device that isn't playing hears its volume this often (each time is a request to
/// Spotify), and the last value on release.
const HEARD: Duration = Duration::from_millis(150);

pub struct DeviceDrag {
    /// begun in the devices popup: it ends with it
    popup: bool,
    what: What,
}

enum What {
    /// the plug, pressed at a cell, and where the pointer is once it has moved off it
    Plug { from: (u16, u16), at: Option<(f64, u16)> },
    /// a device's volume bar; when a value was last sent
    Volume { id: String, scrub: Scrub, sent: Instant },
}

impl App {
    /// A press on a device: its volume bar or the plug is held from now on, another row plays there at once.
    pub(crate) fn device_press(&mut self, hit: Hit, m: MouseEvent, fx: f64, precise: bool) {
        let popup = self.is_open(Modal::Devices);
        self.patchbay.close_at = None;
        match hit {
            Hit::DeviceVolume(i, bar) => {
                let Some(id) = self.devices.get(i).map(|d| d.id.clone()) else { return };
                self.device_highlight(i);
                let scrub = Scrub::press(Bar::Volume, bar, 100, fx, precise);
                self.device_volume(&id, scrub.value as u8, true);
                self.gesture = Some(Gesture::Device(DeviceDrag { popup, what: What::Volume { id, scrub, sent: Instant::now() } }));
            }
            // (the popup's plain list has no plug)
            Hit::DeviceRow(i) if self.devices.get(i).is_some_and(|d| d.active) && (!popup || self.patchbay.pictured) => {
                self.device_highlight(i);
                self.gesture = Some(Gesture::Device(DeviceDrag { popup, what: What::Plug { from: (m.column, m.row), at: None } }));
            }
            Hit::DeviceRow(i) => {
                self.device_highlight(i);
                self.transfer_to(i);
            }
            _ => {}
        }
    }

    pub(crate) fn device_drag(&mut self, m: MouseEvent, fx: f64, coarse: bool) {
        let over = self.socket_at(m.column, m.row);
        let Some(Gesture::Device(d)) = self.gesture.as_mut() else { return };
        match &mut d.what {
            What::Plug { from, at } => {
                if at.is_some() || *from != (m.column, m.row) {
                    *at = Some((fx, m.row));
                    if let Some(i) = over {
                        self.device_highlight(i);
                    }
                }
            }
            What::Volume { id, scrub, sent } => {
                scrub.drag(fx, coarse);
                let send = sent.elapsed() >= HEARD;
                if send {
                    *sent = Instant::now();
                }
                let (id, v) = (id.clone(), scrub.value as u8);
                self.device_volume(&id, v, send);
            }
        }
    }

    /// The release: the plug goes into the socket under it (or back into its own), the volume's last value is sent.
    pub(crate) fn device_release(&mut self, m: MouseEvent) {
        let over = self.socket_at(m.column, m.row);
        let Some(Gesture::Device(d)) = self.gesture.take() else { return };
        if d.popup != self.is_open(Modal::Devices) {
            return;
        }
        match d.what {
            What::Volume { id, scrub, .. } => self.device_volume(&id, scrub.value as u8, true),
            What::Plug { at, .. } => {
                let Some(i) = over else { return };
                // (carried off and put back into its own socket: nothing happened)
                if at.is_none() || !self.devices[i].active {
                    self.transfer_to(i);
                }
            }
        }
    }

    /// A release that was never heard: the volume stays as last heard, the plug goes back.
    pub(crate) fn device_let_go(&mut self, d: DeviceDrag) {
        if let What::Volume { id, scrub, .. } = d.what {
            self.device_volume(&id, scrub.value as u8, true);
        }
    }

    /// Where the plug is held, in the dots of the picture at `r`: in the popup's picture or the Pane's.
    pub(super) fn plug_held(&self, popup: bool, r: ratatui::layout::Rect) -> Option<super::rope::Spot> {
        match &self.gesture {
            Some(Gesture::Device(DeviceDrag { popup: p, what: What::Plug { at: Some((x, y)), .. } })) if *p == popup => Some(in_dots(r, *x, *y)),
            _ => None,
        }
    }

    /// The device whose row is at this cell (never the Jam's).
    fn socket_at(&self, x: u16, y: u16) -> Option<usize> {
        match self.hit_at(x, y) {
            Some(Hit::DeviceRow(i) | Hit::DeviceVolume(i, _)) if i < self.devices.len() => Some(i),
            _ => None,
        }
    }

    fn device_highlight(&mut self, i: usize) {
        match self.popup.as_mut() {
            Some(crate::app::Popup::Devices { sel, .. }) => *sel = i,
            _ => self.patchbay.sel = i,
        }
    }

    /// Shows device `id` at `v` percent and, if `send`, asks for it. The playing one's is the player bar's volume,
    /// heard as it's dragged.
    fn device_volume(&mut self, id: &str, v: u8, send: bool) {
        let Some(d) = self.devices.iter_mut().find(|d| d.id == id) else { return };
        d.volume = Some(v);
        let active = d.active;
        let asked = self.patchbay.volume.as_ref().is_some_and(|h| h.id == id && h.sent == Some(v));
        let sent = if send || active { Some(v) } else { self.patchbay.volume.take().filter(|h| h.id == id).and_then(|h| h.sent) };
        self.patchbay.volume = Some(super::VolumeHold { id: id.into(), v, sent, at: Instant::now() });
        if active {
            self.set_volume(v);
        } else if send && !asked {
            self.send(singularity_proto::Command::SetDeviceVolume { device_id: id.into(), percent: v });
        }
    }
}
