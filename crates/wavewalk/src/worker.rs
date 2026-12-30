// SPDX-License-Identifier: GPL-3.0-or-later

//! Threads that scan, read files and watch for adapters. They report to the
//! interface thread over channels.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

use wavewalk_core::{Bssid, Changes, Limits, Measured, NetworkList, Snapshot};
use wavewalk_source::{
    Adapter, CaptureSource, Refresh, ScanSource, SourceError, list_adapters, list_interfaces,
};

use crate::row::Row;

/// NetworkManager may let a request wait for some seconds first.
const SCAN_TIMEOUT: Duration = Duration::from_secs(20);
/// How often a file that is being read reports progress.
const FILE_STEP: Duration = Duration::from_millis(200);
const ADAPTER_CHECK: Duration = Duration::from_secs(2);
/// Local rules can change when the adapter learns in which country it is.
const DETAILS_CHECK: Duration = Duration::from_secs(10);
/// Reports that wait before a worker pauses.
const WAITING_EVENTS: usize = 16;

/// The networks of one source, history included.
///
/// The worker changes the list and the interface reads histories from it. Hold
/// the lock only briefly. Rows are sent as [`Event`]s instead.
#[derive(Clone)]
pub struct SharedList(Arc<Mutex<NetworkList>>);

impl SharedList {
    fn new(limits: Limits) -> Self {
        Self(Arc::new(Mutex::new(NetworkList::new(limits))))
    }

    pub fn lock(&self) -> MutexGuard<'_, NetworkList> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
pub enum Event {
    Update(Update),
    /// A scan ended, well or not. Results may have come before.
    Scanned(Option<Problem>),
    /// The file has been read.
    FileDone {
        is_incomplete: bool,
    },
    /// The file cannot be read. Nothing follows.
    FileFailed(SourceError),
}

/// What changed. Everything else stays as it is.
#[derive(Debug)]
pub struct Update {
    /// New and changed networks, strongest first.
    pub rows: Vec<Row>,
    pub removed: BTreeSet<Bssid>,
    pub at: SystemTime,
    /// Damaged entries so far.
    pub skipped: usize,
    /// The adapter has told noise at least once.
    pub reports_noise: bool,
    pub reports_survey: bool,
    /// How busy the channels are, by frequency.
    pub measured: BTreeMap<u32, Measured>,
    /// The data comes from a scan that ended well, or from a file.
    pub was_scanned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Source(SourceError),
    Aborted,
    TimedOut,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source(error) => error.fmt(f),
            Self::Aborted => {
                f.write_str("The last scan was cancelled by the driver or another program.")
            }
            Self::TimedOut => f.write_str("The last scan did not finish in time."),
        }
    }
}

enum Command {
    SetRunning(bool),
    SetInterval(Duration),
}

/// A running worker. It ends when this and the events are dropped.
pub struct Session {
    pub list: SharedList,
    commands: mpsc::Sender<Command>,
}

impl Session {
    pub fn set_running(&self, running: bool) {
        // Fails only if the worker has ended. Then its events have too.
        let _ = self.commands.send(Command::SetRunning(running));
    }

    pub fn set_interval(&self, interval: Duration) {
        let _ = self.commands.send(Command::SetInterval(interval));
    }

    /// Scans again and again. `open` is also used to open the source again
    /// after it broke.
    pub fn live<S: ScanSource + 'static>(
        open: impl FnMut() -> Result<S, SourceError> + Send + 'static,
        interval: Duration,
    ) -> io::Result<(Self, async_channel::Receiver<Event>)> {
        let (commands, inbox) = mpsc::channel();
        let (sender, events) = async_channel::bounded(WAITING_EVENTS);
        let list = SharedList::new(Limits::live());
        let mut worker = Live {
            open,
            source: None,
            reporter: Reporter::new(list.clone(), sender),
            inbox,
            is_running: true,
            interval,
        };
        thread::Builder::new()
            .name("scan".into())
            .spawn(move || while worker.step().is_some() {})?;
        Ok((Self { list, commands }, events))
    }

    pub fn file(path: PathBuf) -> io::Result<(Self, async_channel::Receiver<Event>)> {
        let (commands, _) = mpsc::channel();
        let (sender, events) = async_channel::bounded(WAITING_EVENTS);
        let list = SharedList::new(Limits::file());
        let mut reporter = Reporter::new(list.clone(), sender);
        thread::Builder::new().name("file".into()).spawn(move || {
            let last = match read_file(path, &mut reporter) {
                Ok(Some(is_incomplete)) => Event::FileDone { is_incomplete },
                Ok(None) => return,
                Err(error) => Event::FileFailed(error),
            };
            reporter.send(last);
        })?;
        Ok((Self { list, commands }, events))
    }
}

/// Puts new data into the list and tells the interface what changed.
struct Reporter {
    list: SharedList,
    events: async_channel::Sender<Event>,
    reports_noise: bool,
    reports_survey: bool,
}

impl Reporter {
    fn new(list: SharedList, events: async_channel::Sender<Event>) -> Self {
        Self {
            list,
            events,
            reports_noise: false,
            reports_survey: false,
        }
    }

    /// `None` if the interface does not listen any more.
    fn send(&self, event: Event) -> Option<()> {
        self.events.send_blocking(event).ok()
    }

    fn update(&mut self, snapshot: Snapshot, was_scanned: bool) -> Option<()> {
        let at = snapshot.taken_at;
        let surveys = &snapshot.surveys;
        self.reports_noise |= surveys.iter().any(|s| s.noise_dbm.is_some())
            || snapshot.observations.iter().any(|o| o.noise_dbm.is_some());
        self.reports_survey |= surveys
            .iter()
            .any(|s| s.active_ms.is_some() && s.busy_ms.is_some());

        let mut list = self.list.lock();
        let Changes {
            added,
            updated,
            removed,
        } = if was_scanned {
            list.update(snapshot)
        } else {
            list.update_without_scan(snapshot)
        };
        let mut rows: Vec<Row> = added
            .iter()
            .chain(&updated)
            .filter_map(|bssid| list.get(*bssid).map(Row::from))
            .collect();
        let skipped = list.skipped();
        let measured = list.measured().clone();
        drop(list);

        let strength = |row: &Row| row.dbm().unwrap_or(f64::NEG_INFINITY);
        rows.sort_by(|a, b| strength(b).total_cmp(&strength(a)));
        self.send(Event::Update(Update {
            rows,
            removed,
            at,
            skipped,
            reports_noise: self.reports_noise,
            reports_survey: self.reports_survey,
            measured,
            was_scanned,
        }))
    }
}

struct Live<S, F> {
    open: F,
    source: Option<S>,
    reporter: Reporter,
    inbox: mpsc::Receiver<Command>,
    is_running: bool,
    interval: Duration,
}

/// Functions return `None` when the interface has dropped the session.
impl<S: ScanSource, F: FnMut() -> Result<S, SourceError>> Live<S, F> {
    /// One scan and the wait until the next, or the wait during a pause.
    fn step(&mut self) -> Option<()> {
        let begin = Instant::now();
        self.obey_waiting()?;
        if !self.is_running {
            let command = self.inbox.recv().ok()?;
            self.obey(command);
            return Some(());
        }
        let problem = self.scan()?;
        if let Some(Problem::Source(
            SourceError::Netlink(_) | SourceError::UnknownInterface(_) | SourceError::NoAdapter,
        )) = problem
        {
            self.source = None;
        }
        if self.is_running {
            self.reporter.send(Event::Scanned(problem))?;
        }
        while self.is_running {
            let left = self.interval.saturating_sub(begin.elapsed());
            match self.inbox.recv_timeout(left) {
                Ok(command) => self.obey(command),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
        Some(())
    }

    /// Scans once. The inner value tells what went wrong, if anything.
    fn scan(&mut self) -> Option<Option<Problem>> {
        let failed = |error| Some(Some(Problem::Source(error)));
        let source = match &mut self.source {
            Some(source) => source,
            None => {
                let mut source = match (self.open)() {
                    Ok(source) => source,
                    Err(error) => return failed(error),
                };
                // The kernel may have recent results. Show them during the scan.
                match source.snapshot() {
                    Ok(known) => self.reporter.update(known, false)?,
                    Err(error) => return failed(error),
                }
                self.source.insert(source)
            }
        };
        let mut problem = match source.refresh(SCAN_TIMEOUT) {
            Ok(Refresh::Completed { .. } | Refresh::EndOfData) => None,
            Ok(Refresh::Aborted) => Some(Problem::Aborted),
            Ok(Refresh::TimedOut) => Some(Problem::TimedOut),
            Err(error) => Some(Problem::Source(error)),
        };
        let snapshot = source.snapshot();
        self.obey_waiting()?;
        // Nothing should move after "Pause" was pressed.
        if self.is_running {
            match snapshot {
                Ok(snapshot) => self.reporter.update(snapshot, problem.is_none())?,
                // The first problem explains more.
                Err(error) => problem = problem.or(Some(Problem::Source(error))),
            }
        }
        Some(problem)
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::SetRunning(running) => self.is_running = running,
            Command::SetInterval(interval) => self.interval = interval,
        }
    }

    fn obey_waiting(&mut self) -> Option<()> {
        loop {
            match self.inbox.try_recv() {
                Ok(command) => self.obey(command),
                Err(mpsc::TryRecvError::Empty) => return Some(()),
                Err(mpsc::TryRecvError::Disconnected) => return None,
            }
        }
    }
}

/// `None` if the interface does not listen any more, else whether a part of
/// the file could not be read.
fn read_file(path: PathBuf, reporter: &mut Reporter) -> Result<Option<bool>, SourceError> {
    let mut source = CaptureSource::open(&path)?;
    while source.refresh(FILE_STEP)? != Refresh::EndOfData {
        if reporter.update(source.snapshot()?, true).is_none() {
            return Ok(None);
        }
    }
    Ok(Some(source.is_incomplete()))
}

pub type Adapters = Result<Vec<Adapter>, SourceError>;

/// Reports the adapters now and whenever one is plugged in or out.
pub fn watch_adapters() -> io::Result<async_channel::Receiver<Adapters>> {
    let (sender, receiver) = async_channel::bounded(WAITING_EVENTS);
    thread::Builder::new()
        .name("adapters".into())
        .spawn(move || {
            let mut known = None;
            let mut sent = None;
            let mut read_at = Instant::now();
            while !sender.is_closed() {
                // The short list is cheap. Read the details less often.
                let found = list_interfaces();
                let is_changed = known.as_ref() != Some(&found);
                if is_changed || read_at.elapsed() >= DETAILS_CHECK {
                    read_at = Instant::now();
                    let adapters = list_adapters();
                    // Between two changes, a failure says nothing new.
                    if is_changed || adapters.is_ok() && sent.as_ref() != Some(&adapters) {
                        if sender.send_blocking(adapters.clone()).is_err() {
                            return;
                        }
                        sent = Some(adapters);
                    }
                    known = Some(found);
                }
                thread::sleep(ADAPTER_CHECK);
            }
        })?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use wavewalk_source::{MockSource, SourceKind};

    const SOON: Duration = Duration::from_millis(1);

    /// Refreshes end as planned, then always well.
    struct Planned {
        mock: MockSource,
        plan: Arc<Mutex<VecDeque<Result<Refresh, SourceError>>>>,
    }

    impl ScanSource for Planned {
        fn kind(&self) -> SourceKind {
            SourceKind::Mock
        }

        fn refresh(&mut self, timeout: Duration) -> Result<Refresh, SourceError> {
            let next = self.plan.lock().unwrap().pop_front();
            next.unwrap_or_else(|| self.mock.refresh(timeout))
        }

        fn snapshot(&mut self) -> Result<Snapshot, SourceError> {
            self.mock.snapshot()
        }
    }

    fn start(
        plan: Vec<Result<Refresh, SourceError>>,
    ) -> (Session, async_channel::Receiver<Event>, Arc<Mutex<u32>>) {
        let plan = Arc::new(Mutex::new(VecDeque::from(plan)));
        let opened = Arc::new(Mutex::new(0));
        let count = opened.clone();
        let open = move || {
            *count.lock().unwrap() += 1;
            Ok(Planned {
                mock: MockSource::new(20, 7),
                plan: plan.clone(),
            })
        };
        let (session, events) = Session::live(open, SOON).unwrap();
        (session, events, opened)
    }

    fn next_scan(events: &async_channel::Receiver<Event>) -> Option<Problem> {
        loop {
            if let Event::Scanned(problem) = events.recv_blocking().unwrap() {
                return problem;
            }
        }
    }

    #[test]
    fn a_failed_scan_is_reported_and_costs_no_network() {
        let (session, events, opened) = start(vec![
            Ok(Refresh::Completed { channels: None }),
            Err(SourceError::WifiOff),
            Ok(Refresh::TimedOut),
        ]);
        assert_eq!(next_scan(&events), None);
        let before = session.list.lock().len();
        assert_eq!(
            next_scan(&events),
            Some(Problem::Source(SourceError::WifiOff))
        );
        assert!(before > 0 && session.list.lock().len() >= before);
        assert_eq!(next_scan(&events), Some(Problem::TimedOut));
        assert_eq!(next_scan(&events), None);
        assert_eq!(*opened.lock().unwrap(), 1);
    }

    #[test]
    fn a_broken_source_is_opened_again() {
        let broken = SourceError::Netlink("gone".into());
        let (_session, events, opened) = start(vec![Err(broken.clone())]);
        assert_eq!(next_scan(&events), Some(Problem::Source(broken)));
        assert_eq!(next_scan(&events), None);
        assert_eq!(*opened.lock().unwrap(), 2);
    }

    #[test]
    fn pause_and_go_on() {
        let (session, events, _) = start(vec![]);
        next_scan(&events);
        session.set_running(false);
        // What was sent before the pause.
        while events.try_recv().is_ok() {
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(50));
        while events.try_recv().is_ok() {}
        thread::sleep(Duration::from_millis(100));
        assert!(events.is_empty());
        session.set_running(true);
        assert_eq!(next_scan(&events), None);
    }

    #[test]
    fn the_worker_ends_with_its_session() {
        let (session, events, opened) = start(vec![]);
        next_scan(&events);
        drop((session, events));
        let deadline = Instant::now() + Duration::from_secs(5);
        // The thread holds one of the two references.
        while Arc::strong_count(&opened) > 1 {
            assert!(Instant::now() < deadline, "the thread still runs");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn files() {
        let samples = concat!(env!("CARGO_MANIFEST_DIR"), "/../wavewalk-source/samples/");
        let read = |name: &str| {
            let (session, events) = Session::file(format!("{samples}{name}").into()).unwrap();
            let mut rows = 0;
            loop {
                match events.recv_blocking().unwrap() {
                    Event::Update(update) => rows += update.rows.len(),
                    Event::Scanned(_) => panic!("not a scan"),
                    last => return (session.list.lock().len(), rows, last),
                }
            }
        };
        let (networks, rows, last) = read("radiotap.pcap");
        assert!(networks > 0 && rows >= networks, "{networks} {rows}");
        assert!(matches!(last, Event::FileDone { .. }), "{last:?}");
        let (networks, _, last) = read("missing.pcap");
        assert_eq!(networks, 0);
        assert!(matches!(last, Event::FileFailed(SourceError::File(_))));
    }
}
