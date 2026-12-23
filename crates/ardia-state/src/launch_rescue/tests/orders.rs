use std::sync::mpsc::{Receiver, Sender, channel};

use super::*;

const UNFINISHED_BEFORE: u32 = 2;
const REQUESTS: [Request; 3] = [Request::Asked, Request::Cancelled, Request::Asked];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Asked,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    WindowsSays(usize),
    TakesTheLock(usize),
    Writes(usize),
    TheGuardSettles,
}

fn every_order(requests: usize, so_far: &mut Vec<Event>, visit: &mut impl FnMut(&[Event])) {
    use Event::{TakesTheLock, TheGuardSettles, WindowsSays, Writes};
    let done = |event| so_far.contains(&event);
    let holds = |worker: &usize| done(TakesTheLock(*worker)) && !done(Writes(*worker));
    let waits = |worker: &usize| done(WindowsSays(*worker)) && !done(TakesTheLock(*worker));
    let mut next: Vec<Event> = (0..requests)
        .map(WindowsSays)
        .find(|event| !done(*event))
        .into_iter()
        .collect();
    match (0..requests).find(holds) {
        Some(worker) => next.push(Writes(worker)),
        None => next.extend((0..requests).filter(waits).map(TakesTheLock)),
    }
    let settled = done(TheGuardSettles);
    if next.is_empty() {
        visit(so_far);
    }
    if !settled {
        next.push(TheGuardSettles);
    }
    for event in next {
        so_far.push(event);
        every_order(requests, so_far, visit);
        so_far.pop();
    }
}

struct Worker {
    reached: Receiver<Step>,
    go_on: Sender<()>,
    running: JoinHandle<()>,
}

impl Worker {
    fn held_at_the_lock(sign_out: &Arc<SignOut>, dir: &DataDir) -> Worker {
        let (reaches, reached) = channel();
        let (go_on, held) = channel();
        let (sign_out, dir) = (sign_out.clone(), dir.clone());
        let running = std::thread::spawn(move || {
            sign_out
                .note_the_latest_in_steps(&dir, |step| {
                    reaches.send(step).unwrap();
                    held.recv().unwrap();
                })
                .unwrap();
        });
        assert_eq!(reached.recv().unwrap(), Step::Lock);
        Worker {
            reached,
            go_on,
            running,
        }
    }

    fn takes_the_lock(&self) {
        self.go_on.send(()).unwrap();
        assert_eq!(self.reached.recv().unwrap(), Step::Write);
    }

    fn writes(self) {
        self.go_on.send(()).unwrap();
        self.running.join().unwrap();
    }
}

fn replay(dir: &DataDir, order: &[Event]) {
    sign_out::the_guard_writes(dir, UNFINISHED_BEFORE);
    let sign_out = Arc::new(SignOut::default());
    let mut workers: Vec<Option<Worker>> = Vec::new();
    let mut latest_is_noted = false;
    let mut written = false;
    let mut settled = false;
    for (at, event) in order.iter().enumerate() {
        match *event {
            Event::WindowsSays(request) => {
                match REQUESTS[request] {
                    Request::Asked => sign_out.asked(),
                    Request::Cancelled => assert!(sign_out.cancelled()),
                }
                workers.push(Some(Worker::held_at_the_lock(&sign_out, dir)));
                latest_is_noted = false;
            }
            Event::TakesTheLock(worker) => workers[worker].as_ref().unwrap().takes_the_lock(),
            Event::Writes(worker) => {
                workers[worker].take().unwrap().writes();
                written = true;
                latest_is_noted |= worker + 1 == workers.len();
            }
            Event::TheGuardSettles => {
                sign_out::the_guard_writes(dir, 0);
                settled = true;
            }
        }
        let counted = sign_out::count_the_guard_reads(dir);
        let seen = format!("{order:?} at {at}");
        if settled {
            assert_eq!(counted, 0, "{seen}: the start has finished");
        } else if !written {
            assert_eq!(counted, UNFINISHED_BEFORE, "{seen}: the note is too late");
        } else if latest_is_noted {
            let expected = match REQUESTS[workers.len() - 1] {
                Request::Asked => 0,
                Request::Cancelled => UNFINISHED_BEFORE,
            };
            assert_eq!(counted, expected, "{seen}: the latest request wins");
        }
    }
    assert!(latest_is_noted, "{order:?}");
}

#[test]
fn the_latest_request_wins_in_every_order_the_workers_can_run() {
    let (_folder, dir) = data_dir();
    for requests in 1..=REQUESTS.len() {
        let mut orders = 0;
        every_order(requests, &mut Vec::new(), &mut |order| {
            replay(&dir, order);
            orders += 1;
        });
        assert!(orders > requests, "{orders}");
    }
}
