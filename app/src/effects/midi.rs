use std::sync::Mutex;

#[derive(Clone, PartialEq, Debug)]
pub struct Turn {
    pub control: String,
    pub value: f32,
}

static HEARD: Mutex<Vec<[u8; 3]>> = Mutex::new(Vec::new());
const WAITING_MOST: usize = 512;

fn hear(message: [u8; 3]) {
    let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    if heard.len() < WAITING_MOST {
        heard.push(message);
    }
}

pub fn read([status, a, b]: [u8; 3]) -> Option<Turn> {
    let channel = (status & 15) + 1;
    let (control, value) = match status >> 4 {
        8 => (format!("Note {a}"), 0.),
        9 => (format!("Note {a}"), f32::from(b) / 127.),
        11 => (format!("CC {a}"), f32::from(b) / 127.),
        14 => ("Bend".to_owned(), f32::from(u16::from(b) << 7 | u16::from(a)) / 16383.),
        _ => return None,
    };
    let control = if channel == 1 { control } else { format!("{control} ch {channel}") };
    Some(Turn { control, value: value.min(1.) })
}

pub fn take() -> Vec<Turn> {
    std::mem::take(&mut *HEARD.lock().unwrap_or_else(|e| e.into_inner())).into_iter().filter_map(read).collect()
}

#[cfg(any(test, target_os = "macos"))]
fn split(mut bytes: &[u8]) -> Vec<[u8; 3]> {
    let mut found = Vec::new();
    while let [status, rest @ ..] = bytes {
        let (more, whole) = match status {
            0xf0 => (rest.iter().position(|b| *b == 0xf7).map_or(rest.len(), |end| end + 1), false),
            0x80..0xc0 | 0xe0..0xf0 | 0xf2 => (2, true),
            0xc0..0xe0 | 0xf1 | 0xf3 => (1, false),
            _ => (0, false),
        };
        if whole && let [a, b, ..] = rest {
            found.push([*status, *a, *b]);
        }
        bytes = &rest[more.min(rest.len())..];
    }
    found
}

pub use os::Controllers;

#[cfg(target_os = "windows")]
mod os {
    use windows::Win32::Media::Audio::{CALLBACK_FUNCTION, HMIDIIN, midiInClose, midiInGetNumDevs, midiInOpen, midiInReset, midiInStart};
    use windows::Win32::Media::MM_MIM_DATA;

    #[derive(Default)]
    pub struct Controllers {
        open: Vec<HMIDIIN>,
        count: u32,
    }

    unsafe extern "system" fn heard(_: HMIDIIN, kind: u32, _: usize, message: usize, _: usize) {
        if kind == MM_MIM_DATA {
            super::hear([message as u8, (message >> 8) as u8 & 127, (message >> 16) as u8 & 127]);
        }
    }

    impl Controllers {
        pub fn look(&mut self) {
            let count = unsafe { midiInGetNumDevs() };
            if count == self.count {
                return;
            }
            self.close();
            self.count = count;
            for device in 0..count {
                let mut handle = HMIDIIN::default();
                let opened = unsafe { midiInOpen(&mut handle, device, Some(heard as *const () as usize), None, CALLBACK_FUNCTION) };
                if opened == 0 {
                    unsafe { midiInStart(handle) };
                    self.open.push(handle);
                }
            }
        }

        pub fn any(&self) -> bool {
            !self.open.is_empty()
        }

        fn close(&mut self) {
            for handle in self.open.drain(..) {
                unsafe {
                    midiInReset(handle);
                    midiInClose(handle);
                }
            }
        }
    }

    impl Drop for Controllers {
        fn drop(&mut self) {
            self.close();
        }
    }
}

#[cfg(target_os = "macos")]
mod os {
    use coremidi::{Client, InputPort, PacketList, Sources};

    #[derive(Default)]
    pub struct Controllers {
        client: Option<Client>,
        port: Option<InputPort>,
        count: usize,
    }

    fn heard(packets: &PacketList) {
        packets.iter().flat_map(|p| super::split(p.data())).for_each(super::hear);
    }

    impl Controllers {
        pub fn look(&mut self) {
            if self.client.is_none() {
                self.client = Client::new("Rustify").ok();
            }
            let count = Sources::count();
            if count == self.count {
                return;
            }
            self.count = count;
            self.port = self.client.as_ref().and_then(|c| c.input_port("Controllers", heard).ok());
            if let Some(port) = &self.port
                && Sources.into_iter().filter(|source| port.connect_source(source).is_ok()).count() == 0
            {
                self.port = None;
            }
        }

        pub fn any(&self) -> bool {
            self.port.is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_knobs_and_bends_are_told_apart() {
        let turn = |control: &str, value| Some(Turn { control: control.into(), value });
        assert_eq!(read([0x90, 36, 127]), turn("Note 36", 1.));
        assert_eq!([read([0x90, 36, 0]), read([0x80, 36, 64])], [turn("Note 36", 0.), turn("Note 36", 0.)]);
        assert_eq!(read([0xb2, 7, 0]), turn("CC 7 ch 3", 0.));
        assert_eq!(read([0xe0, 127, 127]), turn("Bend", 1.));
        assert_eq!([read([0xf8, 0, 0]), read([0xc0, 1, 0])], [None, None]);
        assert_eq!(split(&[0x90, 36, 127, 0xf8, 0xc0, 5, 0xf0, 1, 2, 3, 0xf7, 0xb0, 7, 64, 0x90, 1]), [[0x90, 36, 127], [0xb0, 7, 64]]);
        hear([0x90, 1, 127]);
        assert!(take().contains(&turn("Note 1", 1.).unwrap()));
        let mut c = Controllers::default();
        c.look();
        c.look();
    }
}
