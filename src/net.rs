use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, Error as WsError, Message};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RoomSignal {
    #[serde(rename = "join")]
    Join { room: String, name: String },
    #[serde(rename = "status")]
    Status {
        name: String,
        is_playing: bool,
        track_title: String,
        bpm: f32,
    },
    #[serde(rename = "chat")]
    Chat { sender: String, text: String },
    #[serde(rename = "system")]
    System { text: String },
}

pub enum NetEvent {
    Connected,
    Disconnected(String),
    Signal(RoomSignal),
    AudioFrame(Vec<u8>),
}

pub struct OnlineB2bClient {
    tx_ctrl: Sender<RoomSignal>,
    pub tx_audio: Sender<Vec<u8>>,
    rx_events: Receiver<NetEvent>,
}

impl OnlineB2bClient {
    pub fn connect(relay_url: String, room: String, dj_name: String) -> Self {
        let (tx_ctrl, rx_ctrl) = mpsc::channel::<RoomSignal>();
        let (tx_audio, rx_audio) = mpsc::channel::<Vec<u8>>();
        let (tx_events, rx_events) = mpsc::channel::<NetEvent>();

        thread::spawn(move || {
            let Ok((mut ws, _)) = connect(&relay_url) else {
                let _ = tx_events.send(NetEvent::Disconnected(format!(
                    "Gagal terhubung ke relay: {relay_url}"
                )));
                return;
            };

            let timeout = Some(Duration::from_millis(5));
            match ws.get_mut() {
                MaybeTlsStream::Plain(s) => {
                    let _ = s.set_read_timeout(timeout);
                    let _ = s.set_nodelay(true);
                }
                MaybeTlsStream::Rustls(s) => {
                    let _ = s.sock.set_read_timeout(timeout);
                    let _ = s.sock.set_nodelay(true);
                }
                _ => {}
            }

            let join_msg = RoomSignal::Join {
                room: room.trim().to_uppercase(),
                name: dj_name,
            };
            if let Ok(txt) = serde_json::to_string(&join_msg) {
                let _ = ws.send(Message::Text(txt));
            }
            let _ = tx_events.send(NetEvent::Connected);

            loop {
                // Kirim kontrol / chat ke room
                while let Ok(sig) = rx_ctrl.try_recv() {
                    if let Ok(txt) = serde_json::to_string(&sig) {
                        if ws.send(Message::Text(txt)).is_err() {
                            let _ = tx_events.send(NetEvent::Disconnected(
                                "Koneksi ke server room terputus.".to_string(),
                            ));
                            return;
                        }
                    }
                }

                // Kirim paket live audio stream ke room
                while let Ok(pcm_pkt) = rx_audio.try_recv() {
                    if ws.send(Message::Binary(pcm_pkt)).is_err() {
                        let _ = tx_events.send(NetEvent::Disconnected(
                            "Stream audio terputus.".to_string(),
                        ));
                        return;
                    }
                }

                // Baca paket masuk dari partner B2B
                match ws.read() {
                    Ok(Message::Text(txt)) => {
                        if let Ok(sig) = serde_json::from_str::<RoomSignal>(&txt) {
                            let _ = tx_events.send(NetEvent::Signal(sig));
                        }
                    }
                    Ok(Message::Binary(bin)) => {
                        let _ = tx_events.send(NetEvent::AudioFrame(bin));
                    }
                    Ok(Message::Close(_)) => {
                        let _ = tx_events
                            .send(NetEvent::Disconnected("Keluar dari room.".to_string()));
                        return;
                    }
                    Ok(_) => {}
                    Err(WsError::Io(ref e))
                        if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
                    {
                    }
                    Err(err) => {
                        let _ = tx_events
                            .send(NetEvent::Disconnected(format!("Koneksi putus: {err}")));
                        return;
                    }
                }
            }
        });

        Self {
            tx_ctrl,
            tx_audio,
            rx_events,
        }
    }

    pub fn send_signal(&self, sig: RoomSignal) {
        let _ = self.tx_ctrl.send(sig);
    }

    pub fn poll(&self) -> Vec<NetEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx_events.try_recv() {
            out.push(ev);
        }
        out
    }
}