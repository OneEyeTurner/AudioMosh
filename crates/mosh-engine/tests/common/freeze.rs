//! A member that must vanish runs on its own runtime thread. Freezing that thread stops every
//! task of the member at once, its endpoint included, so it sends and answers nothing, like a
//! crashed or sleeping machine. Thawing it lets it carry on where it stopped.

use std::sync::mpsc as std_mpsc;

use mosh_core::invite::InvitePolicy;
use mosh_engine::{Room, RoomTicket};
use tokio::sync::{mpsc, oneshot};

use super::endpoint;

/// A member on its own runtime thread.
pub struct Peer {
    pub room: Room,
    pub freeze: mpsc::UnboundedSender<std_mpsc::Receiver<()>>,
}

/// Holds a frozen peer. `thaw` lets it go on; dropping this ends it for good.
pub struct Frozen(std_mpsc::Sender<()>);

impl Frozen {
    pub fn thaw(self) {
        let _ = self.0.send(());
    }
}

impl Peer {
    pub async fn start<F, Fut>(make: F) -> (Peer, Option<RoomTicket>)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: std::future::Future<Output = (Room, Option<RoomTicket>)>,
    {
        let (ready_tx, ready_rx) = oneshot::channel();
        let (freeze, mut freeze_rx) = mpsc::unbounded_channel::<std_mpsc::Receiver<()>>();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let _ = ready_tx.send(make().await);
                while let Some(thaw) = freeze_rx.recv().await {
                    // Blocks the only thread of this runtime: every task of the member stops.
                    if thaw.recv().is_err() {
                        return;
                    }
                }
            });
            // Dropping the runtime drops its tasks without running them again, so a member that
            // was ended never sends another packet.
            rt.shutdown_background();
        });
        let (room, ticket) = ready_rx.await.unwrap();
        (Peer { room, freeze }, ticket)
    }

    pub async fn host(name: &'static str) -> (Peer, RoomTicket) {
        let (p, t) = Peer::start(move || async move {
            let room = Room::host(endpoint().await, name.into()).await.unwrap();
            let (_, ticket) = room.invite(InvitePolicy::OPEN, None).await.unwrap();
            (room, Some(ticket))
        })
        .await;
        (p, t.unwrap())
    }

    pub async fn join(ticket: &RoomTicket, name: &'static str) -> Peer {
        let ticket = ticket.clone();
        let (p, _) = Peer::start(move || async move {
            let room = Room::join(endpoint().await, &ticket, name.into())
                .await
                .unwrap();
            (room, None)
        })
        .await;
        p
    }

    pub fn freeze(&self) -> Frozen {
        let (tx, rx) = std_mpsc::channel();
        self.freeze.send(rx).unwrap();
        Frozen(tx)
    }
}

impl std::ops::Deref for Peer {
    type Target = Room;
    fn deref(&self) -> &Room {
        &self.room
    }
}
