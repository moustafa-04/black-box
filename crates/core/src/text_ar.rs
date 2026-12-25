//! Every Arabic sentence the app says about the network, in one place.

use crate::diagnosis::{FaultKind, Hint, Level, Note, Segment};
use crate::engine::{FindingView, Snapshot, State};
use crate::incident::Incident;
use crate::model::{GapReason, LinkState, Role, TargetId};
use crate::path;
use crate::simulation::Scenario;
use crate::store::{self, Store};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Good,
    Waiting,
    Doubt,
    Bad,
}

/// The answer to "how is the internet right now?".
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Headline {
    pub title: String,
    pub details: Vec<String>,
    pub tone: Tone,
}

/// A number with its unit, which the window sets in different sizes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Quantity {
    pub amount: String,
    pub unit: &'static str,
}

/// Keeps a Latin name or a number with its unit from changing its order inside Arabic text.
pub fn isolate(text: &str) -> String {
    // A number alone has no direction of its own, so it is told: left to right.
    let start = if text.starts_with(|c: char| c.is_ascii_digit()) {
        '\u{2066}'
    } else {
        '\u{2068}'
    };
    format!("{start}{text}\u{2069}")
}

pub fn headline(snapshot: &Snapshot) -> Headline {
    let (title, tone, mut details) = match (&snapshot.state, &snapshot.finding) {
        (State::Waking, _) => (
            "لا توجد بيانات بعد".to_owned(),
            Tone::Waiting,
            vec![match snapshot.link.state {
                LinkState::Down | LinkState::NoGateway => {
                    "جهازك لم يتصل بالشبكة بعد. يحتاج هذا لحظات بعد التشغيل أو السكون."
                }
                _ => "ننتظر أول رد من الشبكة. هذا لا يعني أن النت مقطوع.",
            }
            .to_owned()],
        ),
        (State::Disconnected, _) => {
            let (title, detail) = match snapshot.link.state {
                LinkState::NoGateway => (
                    "الراوتر لم يعطِ جهازك عنوانًا",
                    "جهازك موصول، لكنه بلا عنوان على الشبكة. جرّب إعادة تشغيل الراوتر.",
                ),
                _ => (
                    "جهازك غير متصل بالشبكة",
                    "الكبل مفصول، أو الراوتر مطفأ، أو الواي فاي متوقف.",
                ),
            };
            (title.to_owned(), Tone::Bad, vec![detail.to_owned()])
        }
        (State::PingBlocked, _) => (
            "القياس محجوب، والنت يعمل".to_owned(),
            Tone::Doubt,
            vec!["مواقع الويب تفتح بينما البنق لا يمر، لذلك لا يمكن الحكم على الخط.".to_owned()],
        ),
        (State::Problem, Some(finding)) => (problem(finding), Tone::Bad, explain(finding)),
        (State::Uncertain, Some(finding)) => ("غير مؤكد".to_owned(), Tone::Doubt, doubt(finding)),
        (State::Settling, Some(finding)) => {
            let title = match finding.kind {
                FaultKind::Outage => "عاد النت للتو",
                _ => "زالت المشكلة للتو",
            };
            (title.to_owned(), Tone::Doubt, settling(finding))
        }
        (State::Healthy, _) => (
            "ممتاز".to_owned(),
            Tone::Good,
            vec!["الطريق سليم من جهازك إلى الإنترنت.".to_owned()],
        ),
        _ => (
            "جارٍ القياس".to_owned(),
            Tone::Waiting,
            vec!["نحتاج بضع ثوانٍ قبل الحكم.".to_owned()],
        ),
    };
    if snapshot.gateway_changed && snapshot.state != State::Disconnected {
        details.push(
            "جهازك يستخدم الآن راوترًا أو VPN غير الذي حفظته، فأعد فحص المسار إذا كان التغيير دائمًا."
                .to_owned(),
        );
    }
    let name = |id: TargetId| {
        let station = snapshot.stations.iter().find(|s| s.target.id == id);
        isolate(station.map_or("جهاز على الطريق", |s| &s.target.name))
    };
    let fault = snapshot.finding.as_ref();
    details.extend(snapshot.notes.iter().map(|n| note(n, fault, name)));
    Headline {
        title,
        details,
        tone,
    }
}

fn problem(finding: &FindingView) -> String {
    if finding.kind == FaultKind::Dns {
        return "المواقع لا تفتح، والمشكلة من الـDNS".to_owned();
    }
    let outage = (finding.kind == FaultKind::Outage).then_some(match finding.restless {
        true => "النت يتقطع",
        false => "النت مقطوع",
    });
    match (known_place(finding), outage) {
        (Some(place), None) => format!("المشكلة {}", blame(place)),
        (Some(place), Some(outage)) => format!("{outage}، والمشكلة {}", blame(place)),
        (None, None) => "توجد مشكلة، ومكانها غير مؤكد".to_owned(),
        (None, Some(outage)) => format!("{outage}، والمكان غير مؤكد"),
    }
}

/// The place, if it deserves to be named without a "maybe".
pub(crate) fn known_place(finding: &FindingView) -> Option<Segment> {
    match (&finding.segments[..], finding.level) {
        ([place], Level::Medium | Level::High) => Some(*place),
        _ => None,
    }
}

/// Completes the sentence "the problem is ...".
pub fn blame(segment: Segment) -> &'static str {
    match segment {
        Segment::PcRouter => "بين جهازك والراوتر",
        Segment::RouterProvider => "من الكبل أو الراوتر الوسيط",
        Segment::RouterMiddle => "بين الراوتر والراوتر الوسيط",
        Segment::MiddleProvider => "بين الراوتر الوسيط وجهاز المزوّد",
        Segment::Provider => "من المزوّد",
        Segment::Game => "من سيرفر اللعبة أو طريقه",
        Segment::Dns => "من خدمة أسماء المواقع (DNS)",
    }
}

fn places(segments: &[Segment]) -> String {
    let list: Vec<&str> = segments.iter().map(|s| blame(*s)).collect();
    list.join("، أو ")
}

fn explain(finding: &FindingView) -> Vec<String> {
    let mut details = Vec::new();
    if finding.kind == FaultKind::Dns {
        details.push(
            "الخط سليم، لكن خادم أسماء المواقع لا يرد. جرّب إعادة تشغيل الراوتر أو تغيير الـDNS."
                .to_owned(),
        );
        return details;
    }
    details.push(match finding.kind {
        _ if finding.restless => restless(finding),
        FaultKind::Outage => "لا يصل أي رد من بعد هذه النقطة.".to_owned(),
        FaultKind::Delay => slow(finding),
        FaultKind::LargeLoss => format!(
            "تضيع {} من الحزم الكبيرة بينما تصل الصغيرة.",
            percent(finding.share_pct)
        ),
        _ => format!("تضيع {} من الحزم.", percent(finding.share_pct)),
    });
    if known_place(finding).is_none() {
        details.push(format!("الأقرب أنها {}.", places(&finding.segments)));
        return details;
    }
    use Segment::{Game, MiddleProvider, Provider, RouterProvider};
    let slow = finding.kind == FaultKind::Delay;
    let flaps = finding.kind == FaultKind::Outage && finding.restless;
    let hint = match (finding.hint, &finding.segments[..]) {
        (Some(Hint::Wifi), _) => Some("جهازك على الواي فاي، وقد تكون الإشارة هي السبب."),
        (_, [Provider | Game]) if flaps => None,
        _ if flaps => Some("هذا يشبه كبلًا مرتخيًا، أو جهازًا على الطريق يعيد التشغيل."),
        (Some(Hint::Cut), [RouterProvider | MiddleProvider]) => {
            Some("قد يكون الكبل مفصولًا، أو الراوتر الوسيط أو جهاز المزوّد نفسه مطفأً.")
        }
        (Some(Hint::WeakLink), [Provider | Game]) | (Some(Hint::Congestion), [Game]) => None,
        (Some(Hint::WeakLink), _) => {
            Some("الحزم تضيع دون أن يرتفع البنق، وهذا يشبه كبلًا أو طرف كبل ضعيفًا.")
        }
        // The provider's own queue is where a large download at home piles up.
        (Some(Hint::Congestion), [Provider]) => {
            Some("هذا يشبه ازدحامًا، إما عند المزوّد أو من تحميل كبير في البيت.")
        }
        (Some(Hint::Congestion), _) if slow => {
            Some("هذا يشبه ضغطًا على الخط من تحميل أو من أجهزة أخرى في البيت.")
        }
        (Some(Hint::Congestion), _) => {
            Some("البنق مرتفع أيضًا، وهذا يشبه ضغطًا على الخط من تحميل أو من أجهزة أخرى في البيت.")
        }
        _ => None,
    };
    details.extend(hint.map(str::to_owned));
    details
}

fn doubt(finding: &FindingView) -> Vec<String> {
    let seen = match finding.kind {
        FaultKind::Delay => slow(finding),
        _ => format!("تضيع {} من الحزم.", percent(finding.share_pct)),
    };
    vec![
        seen,
        format!(
            "الدليل ما زال ضعيفًا. الأقرب أن المشكلة {}.",
            places(&finding.segments)
        ),
    ]
}

/// What it is like when it keeps stopping and coming back.
fn restless(finding: &FindingView) -> String {
    let lost = percent(finding.share_pct);
    match (finding.kind, finding.added_ms) {
        (FaultKind::Outage, _) => {
            format!("ينقطع النت ثم يعود بعد ثوانٍ، وتضيع بسبب ذلك {lost} من الحزم.")
        }
        (FaultKind::Loss, _) => {
            format!("تأتي المشكلة وتذهب، وتضيع بسببها {lost} من الحزم.")
        }
        (FaultKind::LargeLoss, _) => {
            format!("تأتي المشكلة وتذهب، وتضيع بسببها {lost} من الحزم الكبيرة.")
        }
        (_, Some(added)) => {
            format!("تأتي المشكلة وتذهب، ويتأخر الرد حينها بنحو {}.", ms(added))
        }
        _ => "تأتي المشكلة وتذهب.".to_owned(),
    }
}

/// What is said right after a fault has stopped.
fn settling(finding: &FindingView) -> Vec<String> {
    vec![
        match known_place(finding) {
            Some(place) => format!("كانت المشكلة {}.", blame(place)),
            None => format!(
                "لم يكن مكان المشكلة مؤكدًا. الأقرب أنها كانت {}.",
                places(&finding.segments)
            ),
        },
        "ننتظر بضع ثوانٍ قبل أن نقول إن النت سليم.".to_owned(),
    ]
}

fn slow(finding: &FindingView) -> String {
    match finding.added_ms {
        Some(added) if added >= 1.0 && comes_and_goes(finding) => format!(
            "يتأخر {} من الردود بنحو {}.",
            percent(finding.share_pct),
            ms(added)
        ),
        Some(added) if added >= 1.0 => format!("الرد أبطأ من المعتاد بنحو {}.", ms(added)),
        _ => "الرد أبطأ من المعتاد.".to_owned(),
    }
}

/// Only some of the replies are late, and the others are as fast as ever.
fn comes_and_goes(finding: &FindingView) -> bool {
    finding.kind == FaultKind::Delay && (finding.restless || finding.share_pct < 70.0)
}

fn percent(value: f64) -> String {
    isolate(&format!("{}%", amount(value)))
}

fn ms(value: f64) -> String {
    isolate(&format!("{} ms", value.round()))
}

fn note(note: &Note, fault: Option<&FindingView>, name: impl Fn(TargetId) -> String) -> String {
    match note {
        Note::IgnoresPing { target } => {
            let consequence = match fault {
                None => " وما بعده سليم، فهذا ليس عطلًا.",
                Some(f) if f.segments.len() > 1 => "، فلا يمكن تحديد المكان أدق من ذلك.",
                Some(_) => "، وهذا وحده ليس عطلًا.",
            };
            format!("{} لا يرد على البنق{consequence}", name(*target))
        }
        Note::NeglectsPing { target } => format!(
            "{} يتأخر في الرد على البنق أو يتجاهل بعضه وما بعده سليم، فهذا ليس عطلًا.",
            name(*target)
        ),
        Note::DestinationOnly { target } => {
            format!("المشكلة عند {} وحده، وباقي النت سليم.", name(*target))
        }
        Note::TooFewToJudge { lost } => {
            format!("ضاعت {} فقط، وهذا لا يكفي للحكم.", packets(*lost))
        }
    }
}

fn packets(count: u32) -> String {
    match count {
        1 => "حزمة واحدة".to_owned(),
        2 => "حزمتان".to_owned(),
        3..=10 => format!("{count} حزم"),
        _ => format!("{count} حزمة"),
    }
}

// ---- the path ---------------------------------------------------------------------------------

pub const LINK_FINE: &str = "سليم";
pub const WAS_HERE: &str = "كان العطل هنا";
pub const MAY_HAVE_BEEN_HERE: &str = "ربما كان هنا";
pub const BEHIND: &str = "خلف العطل";
pub const NOT_MEASURED: &str = "لا يُقاس بعد";
pub const IGNORES_PING: &str = "لا يرد على البنق";
pub const NAMES_FAIL: &str = "الـDNS لا يرد";

/// What is wrong with a link, in a word or two.
pub fn damage(finding: &FindingView, certain: bool) -> &'static str {
    match finding.kind {
        _ if !certain => "ربما هنا",
        FaultKind::Outage if finding.restless => "يتقطع",
        FaultKind::Outage => "مقطوع",
        FaultKind::Delay if comes_and_goes(finding) => "بطيء أحيانًا",
        FaultKind::Delay => "بطيء",
        FaultKind::Loss | FaultKind::LargeLoss | FaultKind::Dns => "تضيع حزم",
    }
}

/// What is wrong between the PC and the router when Windows itself reports it.
pub fn unlinked(state: LinkState) -> &'static str {
    match state {
        LinkState::NoGateway => "بلا عنوان",
        _ => "مفصول",
    }
}

/// Why nothing is said about any link.
pub fn unjudged(state: State) -> &'static str {
    match state {
        State::PingBlocked => "محجوب",
        State::Waking => "لا بيانات",
        _ => "جارٍ القياس",
    }
}

/// How bad a fault is.
pub fn extent(finding: &FindingView) -> Option<Quantity> {
    let size = path::size(finding)?;
    Some(match finding.kind {
        FaultKind::Delay => Quantity {
            amount: format!("+{}", amount(size)),
            unit: "ms",
        },
        _ => Quantity {
            amount: amount(size),
            unit: "%",
        },
    })
}

pub fn reply_time(rtt_us: u32) -> Quantity {
    Quantity {
        amount: amount(f64::from(rtt_us) / 1000.0),
        unit: "ms",
    }
}

/// Decimals only where they matter.
fn amount(value: f64) -> String {
    if value < 9.95 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

// ---- the simulation ---------------------------------------------------------------------------

pub fn scenario(scenario: Scenario) -> &'static str {
    match scenario {
        Scenario::Fine => "النت سليم",
        Scenario::RouterLoss => "ضعف قبل الراوتر",
        Scenario::CableWeak => "كبل ضعيف",
        Scenario::CableBusy => "ضغط على الخط",
        Scenario::CableFlaps => "كبل مرتخٍ",
        Scenario::CableCut => "كبل مقطوع",
        Scenario::ProviderSlow => "بطء عند المزوّد",
        Scenario::ProviderCut => "انقطاع عند المزوّد",
        Scenario::GameSlow => "بطء سيرفر اللعبة",
        Scenario::Unplugged => "كبل الجهاز مفصول",
        Scenario::NamesFail => "تعطّل الـDNS",
        Scenario::PingsBlocked => "البنق محجوب",
        Scenario::SilentDevice => "جهاز لا يرد على البنق",
        Scenario::UnclearPlace => "عطل ومكانه غير واضح",
        Scenario::WeakEvidence => "دليل ضعيف",
        Scenario::Sleep => "سكون الجهاز",
        Scenario::FirstRun => "أول تشغيل",
    }
}

/// What the pretend network does, so that it can be compared with what the app makes of it.
pub fn pretends(scenario: Scenario) -> String {
    let lost = percent(40.0);
    match scenario {
        Scenario::Fine => "كل الوصلات سليمة.",
        Scenario::RouterLoss => {
            return format!("يضيع نحو {lost} من الحزم بين جهازك والراوتر.");
        }
        Scenario::CableWeak => {
            return format!("يضيع نحو {lost} من الحزم بين الراوتر وجهاز المزوّد.");
        }
        Scenario::CableBusy => {
            let late = ms(90.0);
            return format!("يتأخر كل رد نحو {late} بعد الراوتر، كأن أحدًا يحمّل ملفات.");
        }
        Scenario::CableFlaps => "ينقطع الكبل بين الراوتر وجهاز المزوّد نحو 3 ثوانٍ، كل 9 ثوانٍ.",
        Scenario::CableCut => "لا يمر شيء بين الراوتر وجهاز المزوّد.",
        Scenario::ProviderSlow => {
            return format!("يتأخر كل رد نحو {} بعد جهاز المزوّد.", ms(120.0));
        }
        Scenario::ProviderCut => "لا يمر شيء بعد جهاز المزوّد.",
        Scenario::GameSlow => {
            return format!("يتأخر سيرفر اللعبة وحده نحو {}.", ms(110.0));
        }
        Scenario::Unplugged => "كبل الشبكة مفصول من جهازك.",
        Scenario::NamesFail => "الخط سليم، لكن خادم الأسماء لا يرد.",
        Scenario::PingsBlocked => "البنق محجوب، وكل ما عداه يعمل.",
        Scenario::SilentDevice => "جهاز المزوّد يمرّر الحزم ولا يرد على البنق.",
        Scenario::UnclearPlace => {
            return format!("يضيع نحو {lost} من الحزم بعد الراوتر، وجهاز المزوّد لا يرد على البنق.");
        }
        Scenario::WeakEvidence => "تضيع حزمة من كل 14 بعد جهاز المزوّد، وهذا قليل على حكم سريع.",
        Scenario::Sleep => "الجهاز نائم لثوانٍ. الفترة تُسجَّل بلا بيانات، لا انقطاعًا.",
        Scenario::FirstRun => "البرنامج يعمل لأول مرة ولا يعرف المسار بعد.",
    }
    .to_owned()
}

/// One line for the list of events.
pub fn incident(incident: &Incident) -> String {
    let what = match incident.kind {
        FaultKind::Outage => "انقطاع".to_owned(),
        FaultKind::Loss => format!("فقد حزم بنحو {}", percent(incident.loss_pct)),
        FaultKind::LargeLoss => format!("فقد حزم كبيرة بنحو {}", percent(incident.loss_pct)),
        FaultKind::Delay => format!("بطء بنحو {}", ms(incident.added_ms)),
        FaultKind::Dns => return "أسماء المواقع لا تُفتح (DNS)".to_owned(),
    };
    match (&incident.segments[..], incident.level) {
        ([place], Level::Medium | Level::High) if incident.kind == FaultKind::Outage => {
            format!("{what} {}", blame(*place))
        }
        // Without the comma it would read like a share of the cable.
        ([place], Level::Medium | Level::High) => format!("{what}، {}", blame(*place)),
        (all, _) => format!("{what}، والمكان غير مؤكد. الأقرب {}", places(all)),
    }
}

pub fn gap(reason: GapReason) -> &'static str {
    match reason {
        GapReason::AppClosed => "لا توجد بيانات: البرنامج أو الجهاز كان مغلقًا",
        GapReason::Sleep => "لا توجد بيانات: الجهاز كان في وضع السكون",
        GapReason::Paused => "لا توجد بيانات: الجهاز كان متوقفًا",
        GapReason::ClockChange => "لا توجد بيانات: تغيّر وقت الجهاز",
    }
}

/// One line in the list of events: an incident, or a period without data.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventRow {
    pub start: i64,
    pub end: Option<i64>,
    pub text: String,
    /// `None` for a period without data.
    pub level: Option<Level>,
}

/// The latest events, newest first.
pub fn events(store: &Store, limit: u32) -> store::Result<Vec<EventRow>> {
    let incidents = store.incidents(limit)?;
    let gaps = store.gaps(limit)?;
    let mut rows: Vec<EventRow> = incidents
        .iter()
        .map(|i| EventRow {
            start: i.start,
            end: i.end,
            text: incident(i),
            level: Some(i.level),
        })
        .chain(gaps.iter().map(|g| EventRow {
            start: g.start,
            end: Some(g.end),
            text: gap(g.reason).to_owned(),
            level: None,
        }))
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.start));
    rows.truncate(limit as usize);
    Ok(rows)
}

pub fn level(level: Level) -> &'static str {
    match level {
        Level::Low => "غير مؤكد",
        Level::Medium => "ثقة متوسطة",
        Level::High => "ثقة عالية",
    }
}

pub fn role(role: Role) -> &'static str {
    crate::route::default_name(role)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LinkInfo;
    use crate::sim::{targets, Fault, World, SERVER_A};

    fn after(faults: &[Fault], seconds: f64) -> Headline {
        let mut world = World::new(7, targets(false, true));
        world.run(120.0);
        world.net.faults.extend(faults);
        world.run(seconds);
        headline(&world.engine.snapshot())
    }

    #[test]
    fn every_rule_has_its_sentence() {
        for (fault, title) in [
            (
                Fault::Loss(Segment::PcRouter, 0.3),
                "المشكلة بين جهازك والراوتر",
            ),
            (
                Fault::Loss(Segment::RouterProvider, 0.3),
                "المشكلة من الكبل أو الراوتر الوسيط",
            ),
            (Fault::Loss(Segment::Provider, 0.3), "المشكلة من المزوّد"),
            (
                Fault::Loss(Segment::Game, 0.4),
                "المشكلة من سيرفر اللعبة أو طريقه",
            ),
            (
                Fault::Cut(Segment::Provider),
                "النت مقطوع، والمشكلة من المزوّد",
            ),
            (Fault::ServerDown(SERVER_A), "ممتاز"),
        ] {
            let said = after(&[fault], 60.0);
            assert_eq!(said.title, title, "{fault:?} {said:#?}");
        }
    }

    #[test]
    fn a_healthy_line_is_simply_excellent() {
        let said = after(&[], 10.0);
        assert_eq!((said.title.as_str(), said.tone), ("ممتاز", Tone::Good));
    }

    #[test]
    fn the_moment_after_a_fault_is_not_called_excellent() {
        for (fault, title) in [
            (Fault::Cut(Segment::Provider), "عاد النت للتو"),
            (Fault::Delay(Segment::Provider, 90.0), "زالت المشكلة للتو"),
        ] {
            let mut world = World::new(7, targets(false, true));
            world.run(120.0);
            world.run_with(fault, 20.0);
            world.run(5.0);
            let said = headline(&world.engine.snapshot());
            assert_eq!((said.title.as_str(), said.tone), (title, Tone::Doubt));
            assert_eq!(said.details[0], "كانت المشكلة من المزوّد.");
        }
    }

    #[test]
    fn a_line_that_keeps_cutting_out_has_its_own_sentence() {
        let mut world = World::new(7, targets(false, true));
        world.run(120.0);
        for _ in 0..3 {
            world.run_with(Fault::Cut(Segment::RouterProvider), 4.0);
            world.run(6.0);
            let said = headline(&world.engine.snapshot());
            assert_ne!(said.tone, Tone::Good, "{said:#?}");
        }
        let said = headline(&world.engine.snapshot());
        assert_eq!(
            said.title,
            "النت يتقطع، والمشكلة من الكبل أو الراوتر الوسيط"
        );
        assert!(said.details[0].starts_with("ينقطع النت ثم يعود"));
        assert!(said.details[1].contains("كبلًا مرتخيًا"), "{said:#?}");
    }

    #[test]
    fn a_missing_connection_is_named_while_waiting_and_after() {
        for (state, later) in [
            (LinkState::Down, "جهازك غير متصل بالشبكة"),
            (LinkState::NoGateway, "الراوتر لم يعطِ جهازك عنوانًا"),
        ] {
            let mut world = World::new(4, targets(false, true));
            world.net.faults.push(Fault::Unplugged);
            let link = LinkInfo {
                state,
                ..LinkInfo::default()
            };
            world.engine.on_link(world.now, link);
            world.run(5.0);
            let said = headline(&world.engine.snapshot());
            assert_eq!(said.title, "لا توجد بيانات بعد");
            assert!(said.details[0].contains("لم يتصل"), "{said:#?}");
            world.run(60.0);
            assert_eq!(headline(&world.engine.snapshot()).title, later);
        }
    }

    #[test]
    fn a_quiet_device_is_explained_by_name() {
        let said = after(&[Fault::IgnoresPing(Role::Router)], 60.0);
        assert_eq!(said.title, "ممتاز");
        assert!(said.details[1].contains("router"), "{said:#?}");
        assert!(said.details[1].contains("ليس عطلًا"));
    }

    #[test]
    fn a_quiet_device_is_never_called_healthy_behind_a_fault() {
        let mut known = targets(false, true);
        known[1].answers_ping = false;
        let mut world = World::new(5, known);
        world.net.faults = vec![
            Fault::IgnoresPing(Role::Provider),
            Fault::Loss(Segment::Provider, 0.4),
        ];
        world.run(60.0);
        let said = headline(&world.engine.snapshot());
        assert_eq!(said.title, "توجد مشكلة، ومكانها غير مؤكد");
        assert!(said.details[1].starts_with("الأقرب"), "{said:#?}");
        assert!(said.details[2].contains("فلا يمكن تحديد المكان أدق"));
        assert_eq!(said.details.len(), 3);
    }

    #[test]
    fn an_unknown_place_is_admitted() {
        let mut world = World::new(5, targets(false, false));
        world.net.faults.push(Fault::IgnoresPing(Role::Provider));
        world.run(120.0);
        world.net.faults.push(Fault::Cut(Segment::Provider));
        world.run(10.0);
        let said = headline(&world.engine.snapshot());
        assert_eq!(said.title, "النت مقطوع، والمكان غير مؤكد");
        assert!(said.details[1].contains("من الكبل أو الراوتر الوسيط، أو من المزوّد"));
    }

    #[test]
    fn counted_words_follow_arabic_grammar() {
        assert_eq!(packets(1), "حزمة واحدة");
        assert_eq!(packets(2), "حزمتان");
        assert_eq!(packets(7), "7 حزم");
        assert_eq!(packets(12), "12 حزمة");
    }
}
