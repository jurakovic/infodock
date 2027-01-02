//! The sampler (INTERNALS.md, Data flow): one thread that reads the topics sensors subscribe to,
//! each at the shortest interval any of its subscribers asked for, and hands every sample to the
//! bar thread. Providers are shared, so ten sensors on one topic cost one reading per tick.

mod scheduler;
pub mod topics;

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use scheduler::Scheduler;
pub use topics::{
    BATTERY_EVERY, BatterySample, Change, CpuSample, Delivery, DiskSample, FOLDER_NAME_EVERY,
    MemorySample, NetSample, PathSample, Sample, Subscriber, SwapSample, Topic, TopicRequest,
    UptimeSample, VOLUMES_EVERY,
};

use crate::providers::Providers;

enum Message {
    Subscribe {
        subscriber: Subscriber,
        requests: Vec<TopicRequest>,
    },
    /// The system resumed from sleep.
    Resume,
    Changed(Change),
    Shutdown,
}

/// The handle to the sampler thread; cheap to clone, usable from any thread.
#[derive(Clone)]
pub struct Sampler {
    messages: Sender<Message>,
}

/// Reports a [`Change`] from any thread, e.g. from the thread that emptied the Recycle Bin once
/// it is done, so the sampler reads the topics it concerns at once.
#[derive(Clone)]
pub struct ChangeSink(Option<Arc<dyn Fn(Change) + Send + Sync>>);

impl ChangeSink {
    /// Reports nowhere, for tests.
    pub const NONE: Self = Self(None);

    pub fn new(report: impl Fn(Change) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(report)))
    }

    pub fn report(&self, change: Change) {
        if let Some(report) = &self.0 {
            report(change);
        }
    }
}

/// A sampler whose thread has not started yet; subscriptions made meanwhile wait for it.
pub struct Pending {
    queue: Receiver<Message>,
}

impl Sampler {
    pub fn new() -> (Self, Pending) {
        let (messages, queue) = mpsc::channel();
        (Self { messages }, Pending { queue })
    }

    /// Replaces `subscriber`'s topics; an empty list unsubscribes it.
    pub fn subscribe(&self, subscriber: Subscriber, requests: Vec<TopicRequest>) {
        let _ = self.messages.send(Message::Subscribe {
            subscriber,
            requests,
        });
    }

    /// The system resumed from sleep: every topic is read again at once, from new baselines.
    pub fn resume(&self) {
        let _ = self.messages.send(Message::Resume);
    }

    /// Something changed: the topics that follow it are read again at once, e.g.
    /// volumes, disks, paths and folder names when a drive arrived or went.
    pub fn changed(&self, change: Change) {
        let _ = self.messages.send(Message::Changed(change));
    }

    /// Ends the thread.
    pub fn shutdown(&self) {
        let _ = self.messages.send(Message::Shutdown);
    }
}

impl Pending {
    /// Starts the thread; `deliver` runs on it for every sample.
    pub fn start(
        self,
        providers: Providers,
        deliver: Box<dyn Fn(Delivery) + Send>,
    ) -> std::io::Result<JoinHandle<()>> {
        std::thread::Builder::new()
            .name("sampler".into())
            .spawn(move || run(&self.queue, providers, deliver.as_ref()))
    }
}

/// Of the topics nobody subscribes to any more, those whose reader can go: no topic still
/// subscribed shares it (`providers::share_reader`), as one battery's topic shares the power
/// reader with the others and Settings' battery list.
fn forgettable<'a>(
    removed: Vec<Topic>,
    subscribed: impl Iterator<Item = &'a Topic> + Clone,
) -> Vec<Topic> {
    removed
        .into_iter()
        .filter(|topic| {
            !subscribed
                .clone()
                .any(|other| crate::providers::share_reader(topic, other))
        })
        .collect()
}

fn run(queue: &Receiver<Message>, mut providers: Providers, deliver: &dyn Fn(Delivery)) {
    let mut scheduler: Scheduler<Topic, Arc<Sample>, Subscriber> = Scheduler::default();
    // What changed since the last readings: the topics they concern are read now, pushed.
    let mut changes: Vec<Change> = Vec::new();
    loop {
        let message = match scheduler.next_due() {
            Some(at) => queue.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match message {
            Ok(Message::Subscribe {
                subscriber,
                requests,
            }) => {
                let requests: Vec<(Topic, Duration)> = requests
                    .into_iter()
                    .map(|r| (r.topic, r.interval))
                    .collect();
                let caught_up = scheduler.subscribe(subscriber.clone(), &requests, Instant::now());
                for (topic, sample) in caught_up {
                    deliver(Delivery {
                        topic,
                        sample,
                        to: Some(subscriber.clone()),
                        pushed: false,
                    });
                }
                let removed = scheduler.take_removed();
                for topic in forgettable(removed, scheduler.topics()) {
                    providers.forget(&topic);
                }
            }
            Ok(Message::Resume) => {
                providers.resume();
                scheduler.resume(Instant::now());
            }
            Ok(Message::Changed(change)) => {
                scheduler.refresh(Instant::now(), |topic| topic.follows(&change));
                changes.push(change);
            }
            Ok(Message::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        for topic in scheduler.due(now) {
            let deliver = |sample: &Arc<Sample>| {
                deliver(Delivery {
                    topic: topic.clone(),
                    sample: Arc::clone(sample),
                    to: None,
                    pushed: changes.iter().any(|c| topic.follows(c)),
                });
            };
            // A late answer is taken without a new reading, which could come late too, and so on.
            let answered = changes
                .iter()
                .any(|c| matches!(c, Change::Answered(_)) && topic.follows(c));
            let reading = if answered {
                providers.answered(&topic)
            } else {
                providers.sample(&topic)
            };
            match reading {
                Ok(sample) => {
                    let sample = sample.map(Arc::new);
                    if let Some(sample) = &sample {
                        deliver(sample);
                    }
                    if scheduler.sampled(&topic, now, sample) {
                        tracing::info!("{topic:?} can be read again");
                    }
                }
                // After a few in a row, the error is the topic's sample.
                Err(message) => {
                    let error = Arc::new(Sample::Error(message.clone()));
                    if let Some(error) = scheduler.failed(&topic, now, error) {
                        tracing::warn!("{topic:?} cannot be read: {message}");
                        deliver(&error);
                    }
                }
            }
        }
        changes.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::platform::{Capabilities, MonitorInfo, OsAppearance, Platform, PowerStatus};

    #[test]
    fn a_battery_topic_left_keeps_the_power_reader_while_another_is_subscribed() {
        let mut scheduler: Scheduler<Topic, Arc<Sample>, &str> = Scheduler::default();
        let now = Instant::now();
        let every = Duration::from_secs(10);
        scheduler.subscribe("sensor", &[(Topic::Battery(0), every)], now);
        scheduler.subscribe("settings", &[(Topic::Batteries, every)], now);
        scheduler.subscribe("disk", &[(Topic::Disk("C:\\".into()), every)], now);

        // One Battery sensor goes; Settings' battery list still reads the batteries.
        scheduler.subscribe("sensor", &[], now);
        let removed = scheduler.take_removed();
        assert_eq!(removed, [Topic::Battery(0)]);
        assert!(forgettable(removed, scheduler.topics()).is_empty());
        // The last battery topic goes: so does the reader.
        scheduler.subscribe("settings", &[], now);
        let removed = scheduler.take_removed();
        assert_eq!(forgettable(removed, scheduler.topics()), [Topic::Batteries]);
        // Other topics keep their own readers.
        scheduler.subscribe("disk", &[(Topic::Disk("D:\\".into()), every)], now);
        let removed = scheduler.take_removed();
        assert_eq!(
            forgettable(removed, scheduler.topics()),
            [Topic::Disk("C:\\".into())]
        );
    }

    #[test]
    fn delivers_samples_to_subscribers_until_shut_down() {
        let (sampler, pending) = Sampler::new();
        let request = TopicRequest {
            topic: Topic::Uptime,
            interval: Duration::from_millis(100),
        };
        // Queued before the thread starts.
        sampler.subscribe(Subscriber::Sensor("s_1".into()), vec![request.clone()]);
        let (tx, rx) = mpsc::channel();
        let thread = pending
            .start(
                Providers::new(crate::platform::current()),
                Box::new(move |d| {
                    let _ = tx.send(d);
                }),
            )
            .expect("the thread starts");
        let wait = Duration::from_secs(5);
        let first = rx.recv_timeout(wait).expect("a sample");
        assert_eq!(
            (first.topic.clone(), first.to.clone()),
            (Topic::Uptime, None)
        );
        assert!(matches!(*first.sample, Sample::Uptime(_)));

        // A second subscriber gets the newest sample at once, addressed to it.
        sampler.subscribe(Subscriber::Sensor("s_2".into()), vec![request]);
        let catch_up = loop {
            let d = rx.recv_timeout(wait).expect("a delivery");
            if d.to.is_some() {
                break d;
            }
        };
        assert_eq!(catch_up.to, Some(Subscriber::Sensor("s_2".into())));

        sampler.subscribe(Subscriber::Sensor("s_1".into()), Vec::new());
        sampler.subscribe(Subscriber::Sensor("s_2".into()), Vec::new());
        sampler.shutdown();
        thread.join().expect("the thread ends");
    }
    /// The sampler's cost per tick (≤ 2 ms): the topics the first-run layout's
    /// sensors subscribe to, read on this machine's providers as a tick reads them, a tick
    /// every 100 ms; the first, which opens the providers, is one of them. CI's budget check
    /// reads the median.
    #[cfg(windows)]
    #[test]
    #[ignore = "measures a budget; run with --ignored"]
    fn budget_sampler_tick() {
        use crate::test_util::{median, record_budget};

        const TICKS: usize = 50;
        let platform = crate::platform::current();
        let caps = platform.capabilities();
        let registry = crate::sensors::registry::registry();
        let mut topics: Vec<Topic> = Vec::new();
        for entry in crate::config::Config::first_run("1.0.0").layout.all() {
            let sensor = registry.create(entry, &crate::sensors::State::new(), &caps);
            for request in sensor.topics() {
                if !topics.contains(&request.topic) {
                    topics.push(request.topic);
                }
            }
        }
        assert!(topics.contains(&Topic::Cpu), "{topics:?}");
        let mut providers = Providers::new(platform);
        let mut times = Vec::with_capacity(TICKS);
        for _ in 0..TICKS {
            let began = Instant::now();
            for topic in &topics {
                let _ = providers.sample(topic);
            }
            times.push(began.elapsed());
            std::thread::sleep(Duration::from_millis(100));
        }
        record_budget(
            "sampler",
            "Sampler cost per tick",
            median(&mut times),
            Duration::from_millis(2),
            TICKS,
        );
    }

    #[test]
    fn a_folder_has_a_name_once_it_is_there() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let folder = dir.path().join("Stick");
        let topic = Topic::FolderName(folder.to_string_lossy().into_owned());
        // Missing: no sample, which is no error either.
        let mut providers = Providers::new(crate::platform::current());
        assert_eq!(providers.sample(&topic), Ok(None));

        let (sampler, pending) = Sampler::new();
        sampler.subscribe(
            Subscriber::LayoutManager,
            vec![TopicRequest {
                topic: topic.clone(),
                interval: FOLDER_NAME_EVERY,
            }],
        );
        let (tx, rx) = mpsc::channel();
        let thread = pending
            .start(
                providers,
                Box::new(move |d| {
                    let _ = tx.send(d);
                }),
            )
            .expect("the thread starts");
        std::fs::create_dir(&folder).expect("a folder");
        // Not due for a minute, but a drive arrived; on a busy computer the answer can come after
        // the sampler's wait for it, and the next reading takes it.
        let named = (0..20)
            .find_map(|_| {
                sampler.changed(Change::Devices);
                rx.recv_timeout(Duration::from_millis(500)).ok()
            })
            .expect("the folder's name");
        assert_eq!(named.topic, topic);
        assert_eq!(*named.sample, Sample::FolderName("Stick".into()));
        sampler.shutdown();
        thread.join().expect("the thread ends");
    }

    #[test]
    fn a_late_answer_concerns_only_the_topics_of_its_reading() {
        let follows = |topic: Topic, answered: Topic| topic.follows(&Change::Answered(answered));
        let path = |path: &str| Topic::Path(path.into());
        assert!(follows(path("A"), path("A")));
        assert!(!follows(path("B"), path("A")));
        assert!(!follows(Topic::FolderName("A".into()), path("A")));
        assert!(follows(Topic::Battery(1), Topic::Batteries));
        assert!(!follows(Topic::Volumes, Topic::Batteries));
    }

    /// Answers about folders and batteries only after the sampler stopped waiting, and counts how
    /// often it is asked.
    #[derive(Default)]
    struct Slow(AtomicUsize);

    impl Slow {
        fn answer<T>(&self, answer: T) -> T {
            self.0.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(250));
            answer
        }
    }

    impl Platform for Slow {
        fn capabilities(&self) -> Capabilities {
            Capabilities::default()
        }
        fn monitors(&self) -> Vec<MonitorInfo> {
            Vec::new()
        }
        fn appearance(&self) -> OsAppearance {
            OsAppearance::default()
        }
        fn uptime(&self) -> Duration {
            Duration::ZERO
        }
        fn folder_name(&self, path: &str) -> Option<String> {
            self.answer(Some(path.to_owned()))
        }
        fn power_status(&self) -> Result<PowerStatus, String> {
            self.answer(Ok(PowerStatus::default()))
        }
    }

    /// Two readings of one kind, or two topics of one reading, that always come late: each topic
    /// takes its answer, and nothing is read again before it is due.
    #[test]
    fn late_answers_set_off_no_new_readings() {
        for topics in [
            [Topic::FolderName("A".into()), Topic::FolderName("B".into())],
            [Topic::Battery(0), Topic::Battery(1)],
        ] {
            let platform = Arc::new(Slow::default());
            let (sampler, pending) = Sampler::new();
            sampler.subscribe(
                Subscriber::Settings,
                topics
                    .iter()
                    .map(|topic| TopicRequest {
                        topic: topic.clone(),
                        interval: Duration::from_secs(60),
                    })
                    .collect(),
            );
            let (tx, rx) = mpsc::channel();
            let changes = {
                let sampler = sampler.clone();
                ChangeSink::new(move |change| sampler.changed(change))
            };
            let thread = pending
                .start(
                    Providers::new(platform.clone()).with_changes(changes),
                    Box::new(move |d| {
                        let _ = tx.send(d.topic);
                    }),
                )
                .expect("the thread starts");
            let mut missing = topics.to_vec();
            while !missing.is_empty() {
                let answered = rx.recv_timeout(Duration::from_secs(5)).expect("an answer");
                missing.retain(|topic| *topic != answered);
            }
            let readings = platform.0.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(750));
            assert_eq!(platform.0.load(Ordering::SeqCst), readings, "{topics:?}");
            sampler.shutdown();
            thread.join().expect("the thread ends");
        }
    }

    #[test]
    fn a_device_change_reads_the_drive_list_again_at_once() {
        let (sampler, pending) = Sampler::new();
        sampler.subscribe(
            Subscriber::Settings,
            vec![TopicRequest {
                topic: Topic::Volumes,
                interval: VOLUMES_EVERY,
            }],
        );
        let (tx, rx) = mpsc::channel();
        let thread = pending
            .start(
                Providers::new(crate::platform::current()),
                Box::new(move |d| {
                    let _ = tx.send(d);
                }),
            )
            .expect("the thread starts");
        let wait = Duration::from_secs(5);
        let first = rx.recv_timeout(wait).expect("the first list");
        assert!(matches!(*first.sample, Sample::Volumes(_)));
        // Not due for a minute, but a drive arrived.
        sampler.changed(Change::Devices);
        let again = rx.recv_timeout(wait).expect("read again");
        assert_eq!((again.topic, again.to), (Topic::Volumes, None));
        assert!(again.pushed, "news for every subscriber");
        assert!(!first.pushed);
        sampler.shutdown();
        thread.join().expect("the thread ends");
    }
}
