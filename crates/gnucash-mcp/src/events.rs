//! `watch_events` por consultas sucesivas: un stream gRPC compartido, los
//! últimos eventos en memoria y un cursor que dice hasta dónde leyó el cliente.
use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{Mutex, watch};
use tonic::Status;

use crate::client::{Call, Failure};
use crate::pb;
use crate::pb::event_service_client::EventServiceClient;
use crate::types::Events;

/// Eventos que se guardan en memoria.
const CAPACITY: usize = 1024;

/// Posición en los eventos. Solo vale para el proceso y el stream que la
/// crearon: al reabrir el stream pudo haber eventos que nadie vio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cursor {
    process: u64,
    stream: u64,
    next: u64,
}

impl Cursor {
    fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('.').map(|p| p.parse().ok());
        let cursor = Self {
            process: parts.next()??,
            stream: parts.next()??,
            next: parts.next()??,
        };
        parts.next().is_none().then_some(cursor)
    }
}

impl std::fmt::Display for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.process, self.stream, self.next)
    }
}

#[derive(Debug)]
struct State {
    /// Dónde irá el próximo evento.
    tail: Cursor,
    open: bool,
    buffer: VecDeque<pb::Event>,
}

impl State {
    fn push(&mut self, event: pb::Event) {
        if self.buffer.len() == CAPACITY {
            self.buffer.pop_front();
        }
        self.buffer.push_back(event);
        self.tail.next += 1;
    }

    /// Eventos desde `cursor`, o `None` si se perdió alguno.
    fn since(&self, cursor: Cursor) -> Option<impl Iterator<Item = &pb::Event>> {
        let pending = self.tail.next.checked_sub(cursor.next)?;
        let pending = usize::try_from(pending).ok()?;
        let same_stream = (cursor.process, cursor.stream) == (self.tail.process, self.tail.stream);
        (self.open && same_stream && pending <= self.buffer.len())
            .then(|| self.buffer.iter().skip(self.buffer.len() - pending))
    }
}

#[derive(Debug)]
pub struct EventHub {
    state: watch::Sender<State>,
    /// Evita que dos llamadas simultáneas abran dos streams.
    opening: Mutex<()>,
}

impl Default for EventHub {
    fn default() -> Self {
        // Distingue los cursores de una ejecución anterior.
        let process = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(0));
        let tail = Cursor {
            process,
            stream: 0,
            next: 0,
        };
        Self {
            state: watch::Sender::new(State {
                tail,
                open: false,
                buffer: VecDeque::new(),
            }),
            opening: Mutex::new(()),
        }
    }
}

impl EventHub {
    /// Eventos posteriores a `cursor`; espera hasta `wait` si no hay ninguno.
    pub async fn poll(
        &self,
        call: &Call,
        cursor: Option<&str>,
        entity_types: &[String],
        wait: Duration,
    ) -> Result<Events, Failure> {
        let Some(cursor) = cursor else {
            return self.restart(call, false).await;
        };
        let cursor = Cursor::parse(cursor)
            .ok_or_else(|| Failure::Invalid(format!("cursor: valor inválido {cursor:?}")))?;
        let wanted =
            |e: &&pb::Event| entity_types.is_empty() || entity_types.contains(&e.entity_type);

        let mut state = self.state.subscribe();
        let ready = state.wait_for(|s| s.since(cursor).is_none_or(|mut e| e.any(|e| wanted(&e))));
        // Si vence el plazo, se responde con lo que haya.
        let _ = tokio::time::timeout(wait, ready).await.map(drop);
        {
            let state = self.state.borrow();
            if let Some(events) = state.since(cursor) {
                return Ok(Events {
                    events: events.filter(wanted).cloned().map(Into::into).collect(),
                    cursor: state.tail.to_string(),
                    lost: false,
                });
            }
        }
        self.restart(call, true).await
    }

    /// Cursor al final del stream, que se abre si hace falta.
    async fn restart(&self, call: &Call, lost: bool) -> Result<Events, Failure> {
        let _opening = self.opening.lock().await;
        if !self.state.borrow().open {
            self.open(call).await?;
        }
        Ok(Events {
            events: Vec::new(),
            cursor: self.state.borrow().tail.to_string(),
            lost,
        })
    }

    async fn open(&self, call: &Call) -> Result<(), Status> {
        // Cuando el daemon responde ya está suscrito a los eventos del motor.
        let mut stream = EventServiceClient::new(call.channel.clone())
            .watch_events(call.request(pb::WatchEventsRequest::default()))
            .await?
            .into_inner();
        self.state.send_modify(|s| {
            s.tail.stream += 1;
            s.open = true;
            s.buffer.clear();
        });
        let state = self.state.clone();
        tokio::spawn(async move {
            let reason = loop {
                match stream.message().await {
                    Ok(Some(event)) => state.send_modify(|s| s.push(event)),
                    Ok(None) => break "closed by the server".to_owned(),
                    // Incluye DATA_LOSS: el daemon descartó eventos.
                    Err(e) => break format!("{:?}", e.code()),
                }
            };
            tracing::warn!(reason, "event stream ended");
            state.send_modify(|s| s.open = false);
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Cursor = Cursor {
        process: 7,
        stream: 1,
        next: 0,
    };

    fn state(events: usize) -> State {
        let mut s = State {
            tail: START,
            open: true,
            buffer: VecDeque::new(),
        };
        for i in 0..events {
            s.push(pb::Event {
                guid: i.to_string(),
                ..Default::default()
            });
        }
        s
    }

    fn guids(s: &State, next: u64) -> Option<Vec<&str>> {
        let events = s.since(Cursor { next, ..START })?;
        Some(events.map(|e| e.guid.as_str()).collect())
    }

    #[test]
    fn entrega_lo_posterior_al_cursor() {
        let s = state(3);
        assert_eq!(guids(&s, 1), Some(vec!["1", "2"]));
        assert_eq!(guids(&s, 3), Some(vec![]));
        assert_eq!(guids(&s, 4), None, "cursor del futuro");
    }

    #[test]
    fn detecta_eventos_perdidos() {
        let mut s = state(CAPACITY + 2);
        assert_eq!(s.buffer.len(), CAPACITY);
        assert_eq!(guids(&s, 1), None, "ya salió de memoria");
        assert_eq!(guids(&s, 2).map(|g| g.len()), Some(CAPACITY));
        for other in [
            Cursor {
                stream: 2,
                ..s.tail
            },
            Cursor {
                process: 8,
                ..s.tail
            },
        ] {
            assert!(s.since(other).is_none());
        }
        s.open = false;
        assert!(s.since(s.tail).is_none(), "stream cortado");
    }

    #[test]
    fn cursor_ida_y_vuelta() {
        assert_eq!(Cursor::parse(&START.to_string()), Some(START));
        for s in ["", "1.2", "1.2.3.4", "a.b.c", "1.2.-3"] {
            assert_eq!(Cursor::parse(s), None, "{s:?}");
        }
    }
}
