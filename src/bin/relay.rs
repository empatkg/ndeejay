use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tungstenite::{accept, Error as WsError, Message};

struct ClientHandle {
    name: String,
    tx: Sender<Message>,
}

type Rooms = Arc<Mutex<HashMap<String, HashMap<usize, ClientHandle>>>>;

fn main() {
    let port = env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let addr = format!("0.0.0.0:{port}");
    let listener = TcpListener::bind(&addr).expect("Gagal bind port relay");
    println!("ndeejay-relay aktif di {addr}");

    let rooms: Rooms = Arc::new(Mutex::new(HashMap::new()));
    let mut next_id: usize = 1;

    for stream in listener.incoming().flatten() {
        let client_id = next_id;
        next_id += 1;
        let rooms_clone = Arc::clone(&rooms);
        thread::spawn(move || handle_client(stream, client_id, rooms_clone));
    }
}

fn handle_client(stream: TcpStream, client_id: usize, rooms: Rooms) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));

    let Ok(mut ws) = accept(stream) else {
        return;
    };
    let _ = ws.get_mut().set_read_timeout(Some(Duration::from_millis(5)));

    let (tx, rx) = mpsc::channel::<Message>();
    let mut current_room: Option<String> = None;
    let mut dj_name = format!("DJ-{client_id}");

    loop {
        while let Ok(out_msg) = rx.try_recv() {
            if ws.send(out_msg).is_err() {
                cleanup(client_id, &current_room, &dj_name, &rooms);
                return;
            }
        }

        match ws.read() {
            Ok(Message::Text(txt)) => {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    if val.get("type").and_then(|v| v.as_str()) == Some("join") {
                        let room = val
                            .get("room")
                            .and_then(|v| v.as_str())
                            .unwrap_or("MAIN")
                            .trim()
                            .to_uppercase();
                        dj_name = val
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&dj_name)
                            .to_string();

                        let mut map = rooms.lock().unwrap();
                        let peers = map.entry(room.clone()).or_default();
                        let notice = Message::Text(
                            json!({ "type": "system", "text": format!("{dj_name} masuk ke room {room}") })
                                .to_string(),
                        );
                        for p in peers.values() {
                            let _ = p.tx.send(notice.clone());
                        }
                        peers.insert(
                            client_id,
                            ClientHandle {
                                name: dj_name.clone(),
                                tx: tx.clone(),
                            },
                        );
                        current_room = Some(room);
                    } else if let Some(ref room) = current_room {
                        broadcast(room, client_id, Message::Text(txt), &rooms);
                    }
                }
            }
            Ok(Message::Binary(bin)) => {
                if let Some(ref room) = current_room {
                    broadcast(room, client_id, Message::Binary(bin), &rooms);
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(WsError::Io(ref e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => break,
        }
    }

    cleanup(client_id, &current_room, &dj_name, &rooms);
}

fn broadcast(room: &str, sender_id: usize, msg: Message, rooms: &Rooms) {
    if let Ok(map) = rooms.lock() {
        if let Some(peers) = map.get(room) {
            for (&id, peer) in peers {
                if id != sender_id {
                    let _ = peer.tx.send(msg.clone());
                }
            }
        }
    }
}

fn cleanup(client_id: usize, current_room: &Option<String>, dj_name: &str, rooms: &Rooms) {
    if let Some(room) = current_room {
        if let Ok(mut map) = rooms.lock() {
            if let Some(peers) = map.get_mut(room) {
                peers.remove(&client_id);
                let notice = Message::Text(
                    json!({ "type": "system", "text": format!("{dj_name} keluar dari room.") })
                        .to_string(),
                );
                for p in peers.values() {
                    let _ = p.tx.send(notice.clone());
                }
                if peers.is_empty() {
                    map.remove(room);
                }
            }
        }
    }
}