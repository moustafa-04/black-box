//! Every Arabic sentence the app says about the network, in one place.

use crate::diagnosis::{FaultKind, Hint, Level, Note, Segment};
use crate::engine::{FindingView, Snapshot, State};
use crate::incident::Incident;
use crate::model::{GapReason, LinkState, Role, Target, TargetId};
use crate::moment::{self, Cause, Explanation, Facts, Moment};
use crate::path;
use crate::pc::{Load, Part, Usage};
use crate::review::{Culprit, Origins, Outcome};
use crate::runner::Listening;
use crate::schedule::Mode;
use crate::simulation::Scenario;
use crate::store::{self, Store};
use crate::stream::{Direction, ServerView, FELT_MS};
use crate::timeline::Lane;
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
    /// How sure the title is, where that is a question.
    pub level: Option<Level>,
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
            std::iter::once("مواقع الويب تفتح بينما البنق لا يمر، لذلك لا يمكن الحكم على الخط.")
                .map(str::to_owned)
                .chain(snapshot.server.as_ref().map(still_heard))
                .collect(),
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
            vec![match snapshot.server {
                Some(_) => "الطريق سليم من جهازك إلى سيرفر اللعبة.",
                None => "الطريق سليم من جهازك إلى الإنترنت.",
            }
            .to_owned()],
        ),
        _ => (
            "نقيس الآن".to_owned(),
            Tone::Waiting,
            vec!["نحتاج بضع ثوانٍ قبل الحكم.".to_owned()],
        ),
    };
    let playing = snapshot.mode == Mode::Match;
    if let Some(load) = snapshot.strained.as_ref().filter(|_| playing) {
        details.push(strained(load));
    }
    if snapshot.gateway_changed && snapshot.state != State::Disconnected {
        details.push(
            "جهازك يستخدم الآن راوترًا أو VPN غير الذي حفظته، فأعد فحص المسار إذا كان التغيير دائمًا."
                .to_owned(),
        );
    }
    let target = |id: TargetId| {
        let mut all = snapshot.stations.iter().map(|s| &s.target);
        all.find(|t| t.id == id)
    };
    let fault = snapshot.finding.as_ref();
    details.extend(snapshot.notes.iter().map(|n| note(n, fault, target)));
    Headline {
        title,
        details,
        tone,
        // Windows itself says when there is no connection.
        level: fault
            .filter(|_| snapshot.state != State::Disconnected)
            .map(sureness),
    }
}

/// Where a fault is can be known for sure. That this PC is behind it is only a good guess: the
/// line got slow when it began to use it.
fn sureness(finding: &FindingView) -> Level {
    match finding.own_traffic() {
        Some(_) => finding.level.min(Level::Medium),
        None => finding.level,
    }
}

/// Where pings are blocked, the game's own packets are all that is left to look at.
fn still_heard(server: &ServerView) -> String {
    let longest = ms(f64::from(server.longest_gap_ms));
    format!("حزم سيرفر اللعبة تصل، وأطول انتظار بين حزمتين في آخر دقيقة {longest}.")
}

fn strained(load: &Load) -> String {
    let culprit = load.culprit().map_or(String::new(), |name| {
        format!("، وأكثر ما يشغله غير اللعبة {}", isolate(name))
    });
    if load.stood_still() {
        return format!("تجمّد جهازك نفسه قبل لحظات{culprit}، وهذا يبدو كاللاق.");
    }
    let busy = percent(load.cpu_pct.round());
    format!("المعالج في جهازك مشغول بنسبة {busy}{culprit}، وقد تحس بلاق بسببه حتى والنت سليم.")
}

fn problem(finding: &FindingView) -> String {
    if finding.kind == FaultKind::Dns {
        return "المواقع لا تفتح، والمشكلة من الـDNS".to_owned();
    }
    if let Some(usage) = finding.own_traffic() {
        return format!("الخط مزدحم، والسبب {}", own_use(usage));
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
        FaultKind::Stall => stalls(finding),
        _ => format!("تضيع {} من الحزم.", percent(finding.share_pct)),
    });
    details.extend(finding.direction.map(one_way));
    if let Some(usage) = finding.own_traffic() {
        details.extend(own_traffic(usage));
        return details;
    }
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
    let congested = finding.hint == Some(Hint::Congestion);
    match finding.usage.as_ref().filter(|_| congested) {
        Some(usage) => details.extend(own_traffic(usage)),
        None => details.extend(hint.map(str::to_owned)),
    }
    details
}

/// What this PC has to do with a line that is slow now.
fn own_traffic(usage: &Usage) -> [String; 2] {
    match usage.part {
        Part::Cause => [format!("بدأ هذا مع {}.", flow(usage)), OTHERS.to_owned()],
        Part::None => [
            "جهازك لا يكاد يستخدم النت الآن، فقد يكون السبب جهازًا آخر في البيت.".to_owned(),
            OTHERS.to_owned(),
        ],
        Part::Unclear => [
            format!("يوجد الآن {}، لكن لا يظهر إن كان هو السبب.", flow(usage)),
            OTHERS.to_owned(),
        ],
    }
}

const OTHERS: &str = "استهلاك الأجهزة الأخرى لا يظهر هنا.";

/// The game server's own packets stop for moments.
fn stalls(finding: &FindingView) -> String {
    let longest = finding.stall_ms.map_or(String::new(), |stall| {
        format!("، وأطولها {}", ms(f64::from(stall)))
    });
    format!("تتوقف حزم السيرفر للحظات{longest}، بينما يرد باقي النت بلا ضياع.")
}

/// Which of the two is lost: what this PC sends, or what comes to it.
fn one_way(direction: Direction) -> String {
    match direction {
        Direction::Upload => {
            "الضائع هو ما يرسله جهازك، لا ما يصل إليه. وهذا يجعلك ترتد إلى الخلف في اللعبة، لأن السيرفر لا يستلم كل حركاتك."
        }
        Direction::Download => "الضائع هو ما يصل إلى جهازك، لا ما يرسله.",
    }
    .to_owned()
}

/// How this PC uses the line, and with which program.
fn flow(usage: &Usage) -> String {
    let (what, kbps) = direction(usage.down_kbps, usage.up_kbps);
    let program = match (&usage.program, usage.exact) {
        (Some(name), true) => format!(" من {}", isolate(name)),
        (Some(name), false) => format!("، غالبًا من {}", isolate(name)),
        (None, _) => String::new(),
    };
    format!("{what} على جهازك بنحو {}{program}", rate(kbps))
}

fn direction(down_kbps: f64, up_kbps: f64) -> (&'static str, f64) {
    if down_kbps >= up_kbps {
        ("تحميل", down_kbps)
    } else {
        ("رفع", up_kbps)
    }
}

fn rate(kbps: f64) -> String {
    isolate(&format!("{} Mbps", amount(kbps / 1000.0)))
}

fn doubt(finding: &FindingView) -> Vec<String> {
    let seen = match finding.kind {
        FaultKind::Delay => slow(finding),
        FaultKind::Stall => stalls(finding),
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
        (FaultKind::Stall, _) => format!("تأتي المشكلة وتذهب. {}", stalls(finding)),
        (_, Some(added)) => {
            format!("تأتي المشكلة وتذهب، ويتأخر الرد حينها بنحو {}.", ms(added))
        }
        _ => "تأتي المشكلة وتذهب.".to_owned(),
    }
}

/// What is said right after a fault has stopped.
fn settling(finding: &FindingView) -> Vec<String> {
    vec![
        match (finding.own_traffic(), known_place(finding)) {
            (Some(usage), _) => format!("كان الخط مزدحمًا، والسبب {}.", flow(usage)),
            (None, Some(place)) => format!("كانت المشكلة {}.", blame(place)),
            (None, None) => format!(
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

/// Short times have a decimal, as they do on the path.
fn ms(value: f64) -> String {
    isolate(&format!("{} ms", amount(value).trim_end_matches(".0")))
}

fn note<'a>(
    note: &Note,
    fault: Option<&FindingView>,
    target: impl Fn(TargetId) -> Option<&'a Target>,
) -> String {
    let name = |id: TargetId| isolate(target(id).map_or("جهاز على الطريق", |t| &t.name));
    match note {
        Note::IgnoresPing { target } => {
            let consequence = match fault {
                None => " وما بعده سليم، فهذا ليس عطلًا.",
                Some(f) if f.segments.len() > 1 => "، فلا يمكن تحديد المكان أدق من ذلك.",
                Some(_) => "، وهذا وحده ليس عطلًا.",
            };
            format!("{} لا يرد على البنق{consequence}", name(*target))
        }
        Note::NeglectsPing { target: id } => {
            let excuse = match target(*id).map(|t| t.role) {
                Some(Role::Game) => "، لكن حزمه تصل بانتظام",
                _ => " وما بعده سليم",
            };
            format!(
                "{} يتأخر في الرد على البنق أو يتجاهل بعضه{excuse}، فهذا ليس عطلًا.",
                name(*id)
            )
        }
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
pub const IGNORES_PING: &str = "لا يرد على البنق";
pub const STAND_IN: &str = "البنق لأقرب جهاز قبله";
pub const NAMES_FAIL: &str = "الـDNS لا يرد";

/// Why nothing is known about the way to the game server.
pub fn not_measured(listening: Listening) -> &'static str {
    match listening {
        Listening::Off => "لا يُقاس الآن",
        Listening::Unsupported
        | Listening::Missing
        | Listening::Outdated
        | Listening::Fails { .. } => "لا يُقاس",
        // The game runs, but it exchanges no packets with a server.
        Listening::Works => "لا مباراة الآن",
    }
}

/// What is wrong with a link, in a word or two.
pub fn damage(finding: &FindingView, certain: bool) -> &'static str {
    match finding.kind {
        _ if !certain => "ربما هنا",
        FaultKind::Outage if finding.restless => "يتقطع",
        FaultKind::Outage => "مقطوع",
        FaultKind::Delay if finding.own_traffic().is_some() => "مزدحم",
        FaultKind::Delay if comes_and_goes(finding) => "بطيء أحيانًا",
        FaultKind::Delay => "بطيء",
        FaultKind::Stall => "تتوقف حزمه",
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

/// Why nothing is said about the line.
pub fn unjudged(state: State) -> &'static str {
    match state {
        State::PingBlocked => "محجوب",
        State::Waking => "لا بيانات",
        _ => "نقيس الآن",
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
        FaultKind::Stall => Quantity {
            amount: amount(size),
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
        // On its own, `format!` would make 40 of 40.5, and the page makes it 41.
        value.round().to_string()
    }
}

// ---- the small window during play --------------------------------------------------------------

pub const NOTED: &str = "سُجّلت اللحظة";
pub const THIS_PC: &str = "جهازك";
pub const BLOCKED: &str = "القياس محجوب";
pub const UNCLEAR: &str = "غير مؤكد";
pub const JUST_OVER: &str = "زالت للتو";

/// A place in as few words as possible.
pub fn word(segment: Segment) -> &'static str {
    match segment {
        Segment::PcRouter => "الراوتر",
        Segment::RouterProvider => "الكبل",
        Segment::RouterMiddle => "قبل الوسيط",
        Segment::MiddleProvider => "بعد الوسيط",
        Segment::Provider => "المزوّد",
        Segment::Game => "السيرفر",
        Segment::Dns => "الـDNS",
    }
}

pub fn perhaps(segment: Segment) -> String {
    format!("ربما {}", word(segment))
}

pub fn extent_in_short(finding: &FindingView, at: i64) -> Option<String> {
    Some(match finding.kind {
        FaultKind::Dns => "لا يرد".to_owned(),
        FaultKind::Outage if finding.restless => "يتقطع".to_owned(),
        FaultKind::Outage => match (at - finding.since).max(0) / 1000 {
            seconds @ ..90 => format!("مقطوع منذ {seconds} ث"),
            seconds => format!("مقطوع منذ {} د", seconds / 60),
        },
        FaultKind::Delay => {
            let Quantity { amount, unit } = extent(finding)?;
            // The sign would otherwise change sides.
            format!("\u{2066}{amount} {unit}\u{2069}")
        }
        FaultKind::Stall => format!("توقف {}", ms(path::size(finding)?)),
        FaultKind::Loss | FaultKind::LargeLoss => {
            format!("ضياع {}", percent(path::size(finding)?))
        }
    })
}

/// A program on this PC fills the line.
pub fn own_use(usage: &Usage) -> String {
    let (what, _) = direction(usage.down_kbps, usage.up_kbps);
    format!("{what} على جهازك")
}

/// What is wrong with a PC that is too busy.
pub fn strain(load: &Load) -> String {
    if load.stood_still() {
        return "تجمّد لحظة".to_owned();
    }
    format!("المعالج {}", percent(load.cpu_pct.round()))
}

/// The reason for a moment of lag.
pub fn suspect(verdict: &Explanation) -> String {
    let suspect = match (&verdict.cause, verdict.level) {
        (Cause::Nothing, _) => return "القياسات سليمة".to_owned(),
        (Cause::Unknown, _) => return "القياسات لا تكفي".to_owned(),
        (Cause::Line { segments, .. }, level) => match (&segments[..], level) {
            ([place], Level::Medium | Level::High) => word(*place).to_owned(),
            ([place], _) => return perhaps(*place),
            _ => return "السبب غير مؤكد".to_owned(),
        },
        (Cause::OwnTraffic, _) => match &verdict.facts.usage {
            Some(usage) => own_use(usage),
            None => THIS_PC.to_owned(),
        },
        (Cause::Pc, _) => THIS_PC.to_owned(),
    };
    format!("الأرجح: {suspect}")
}

// ---- the simulation ---------------------------------------------------------------------------

pub fn scenario(scenario: Scenario) -> &'static str {
    match scenario {
        Scenario::Fine => "النت سليم",
        Scenario::RouterLoss => "ضعف قبل الراوتر",
        Scenario::CableWeak => "كبل ضعيف",
        Scenario::UploadLoss => "ضياع في الرفع",
        Scenario::CableBusy => "ضغط على الخط",
        Scenario::OwnDownload => "تحميل من جهازك",
        Scenario::CableFlaps => "كبل مرتخٍ",
        Scenario::CableCut => "كبل مقطوع",
        Scenario::ProviderSlow => "بطء عند المزوّد",
        Scenario::ProviderCut => "انقطاع عند المزوّد",
        Scenario::GameSlow => "بطء سيرفر اللعبة",
        Scenario::ServerStalls => "توقف سيرفر اللعبة",
        Scenario::BusyPc => "معالج ممتلئ",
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
        Scenario::UploadLoss => {
            let lost = percent(30.0);
            return format!("يضيع نحو {lost} مما يرسله جهازك بعد الراوتر، ويصل كل ما يُرسَل إليه.");
        }
        Scenario::CableBusy => {
            let late = ms(90.0);
            return format!(
                "يتأخر كل رد نحو {late} بعد الراوتر، كأن جهازًا آخر في البيت يحمّل ملفات."
            );
        }
        Scenario::OwnDownload => {
            return format!(
                "يتأخر كل رد نحو {} بعد الراوتر، بينما يحمّل {} على جهازك.",
                ms(90.0),
                isolate("steam.exe")
            );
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
        Scenario::ServerStalls => "تتوقف حزم سيرفر اللعبة نصف ثانية كل ثانيتين، وباقي النت سليم.",
        Scenario::BusyPc => "الشبكة سليمة، لكن المعالج ممتلئ ولا يترك وقتًا للعبة.",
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

/// One line for the list of events, and how sure it is.
pub fn incident(incident: &Incident) -> (String, Level) {
    let own = incident.usage.as_ref().filter(|_| incident.is_homemade());
    match own {
        Some(usage) => (
            format!("بطء بنحو {}، والسبب {}", ms(incident.added_ms), flow(usage)),
            incident.level.min(Level::Medium),
        ),
        None => (fault(incident), incident.level),
    }
}

fn fault(incident: &Incident) -> String {
    let what = match incident.kind {
        FaultKind::Outage => "انقطاع".to_owned(),
        FaultKind::Loss => format!("فقد حزم بنحو {}", percent(incident.loss_pct)),
        FaultKind::LargeLoss => format!("فقد حزم كبيرة بنحو {}", percent(incident.loss_pct)),
        FaultKind::Delay => format!("بطء بنحو {}", ms(incident.added_ms)),
        FaultKind::Stall => match incident.stall_ms {
            Some(stall) => format!("توقف الحزم حتى {}", ms(f64::from(stall))),
            None => "توقف الحزم للحظات".to_owned(),
        },
        FaultKind::Dns => return "أسماء المواقع لا تُفتح (DNS)".to_owned(),
    };
    match (&incident.segments[..], incident.level) {
        ([place], Level::Medium | Level::High) if incident.kind == FaultKind::Outage => {
            format!("{what} {}", blame(*place))
        }
        (all, level) => with_place(&what, all, level),
    }
}

fn with_place(what: &str, segments: &[Segment], level: Level) -> String {
    match (segments, level) {
        // Without the comma it would read like a share of the cable.
        ([place], Level::Medium | Level::High) => format!("{what}، {}", blame(*place)),
        (all, _) => format!("{what}، والمكان غير مؤكد. الأقرب {}", places(all)),
    }
}

/// What else is known about a fault that is over.
pub fn aftermath(incident: &Incident) -> Vec<String> {
    use Segment::{Game, MiddleProvider, PcRouter, Provider, RouterProvider};
    let mut details: Vec<String> = incident.direction.map(one_way).into_iter().collect();
    if let Some(usage) = incident.usage.as_ref() {
        match usage.part {
            Part::Cause => {}
            Part::Unclear => details.push(format!(
                "كان هناك {}، ولا يظهر إن كان هو السبب.",
                flow(usage)
            )),
            Part::None => details.push(
                "لم يكن جهازك يستخدم النت تقريبًا، فقد يكون السبب جهازًا آخر في البيت.".to_owned(),
            ),
        }
        details.push(OTHERS.to_owned());
        return details;
    }
    if incident.level == Level::Low {
        return details;
    }
    let hint = match (incident.hint, &incident.segments[..]) {
        (Some(Hint::Wifi), _) => "كان جهازك على الواي فاي، وقد تكون الإشارة هي السبب.",
        (Some(Hint::Cut), [PcRouter]) => "الأقرب أن كبل جهازك انفصل، أو أن الراوتر انطفأ.",
        (Some(Hint::Cut), [RouterProvider | MiddleProvider]) => {
            "قد يكون الكبل انفصل، أو انطفأ الراوتر الوسيط أو جهاز المزوّد."
        }
        (Some(Hint::WeakLink), segments) if !matches!(segments, [Provider | Game]) => {
            "ضاعت الحزم دون أن يرتفع البنق، وهذا يشبه كبلًا أو طرف كبل ضعيفًا."
        }
        (Some(Hint::Congestion), [Provider]) => {
            "ارتفع البنق، وهذا يشبه ازدحامًا عند المزوّد أو تحميلًا كبيرًا في البيت."
        }
        (Some(Hint::Congestion), segments) if segments != [Game] => {
            "ارتفع البنق، وهذا يشبه ضغطًا على الخط من تحميل أو من أجهزة أخرى في البيت."
        }
        _ => return details,
    };
    details.push(hint.to_owned());
    details
}

pub fn gap(reason: GapReason) -> &'static str {
    match reason {
        GapReason::AppClosed => "لا توجد بيانات: البرنامج أو الجهاز كان مغلقًا",
        GapReason::Sleep => "لا توجد بيانات: الجهاز كان في وضع السكون",
        GapReason::Paused => "لا توجد بيانات: الجهاز كان متوقفًا",
        GapReason::ClockChange => "لا توجد بيانات: تغيّر وقت الجهاز",
    }
}

// ---- the timeline -----------------------------------------------------------------------------

pub const NOT_YET: &str = "لم يكن البرنامج قد بدأ التسجيل";
pub const NO_DATA: &str = "لا توجد بيانات";
pub const BLOCKED_THEN: &str = "كان القياس محجوبًا، وهذا ليس انقطاعًا";
pub const WAS_FINE: &str = "كان النت سليمًا";
pub const NO_CLEAR_FAULT: &str = "لا عطل واضحًا في هذه اللحظة";
pub const NOT_COUNTED: &str = "هذه الفترة لا تُحسب عطلًا.";

/// The name of a row.
pub fn lane(lane: Lane) -> &'static str {
    match lane {
        Lane::Pc => THIS_PC,
        Lane::PcRouter => word(Segment::PcRouter),
        Lane::RouterMiddle => word(Segment::RouterMiddle),
        Lane::MiddleProvider => word(Segment::MiddleProvider),
        Lane::RouterProvider => word(Segment::RouterProvider),
        Lane::Provider => word(Segment::Provider),
        Lane::Game => word(Segment::Game),
        Lane::Dns => word(Segment::Dns),
    }
}

/// Faults that are too close together to be shown one by one.
pub fn several_faults(count: u32, longest: &str) -> String {
    match count {
        2 => format!("عطلان متقاربان. أطولهما: {longest}"),
        3..=10 => format!("{count} أعطال متقاربة. أطولها: {longest}"),
        _ => format!("{count} عطلًا متقاربًا. أطولها: {longest}"),
    }
}

/// What one public server left unanswered.
#[derive(Debug, Clone, Copy)]
pub struct Lost<'a> {
    pub name: &'a str,
    pub sent: u32,
    pub lost: u32,
}

impl Lost<'_> {
    pub fn share(&self) -> f64 {
        f64::from(self.lost) / f64::from(self.sent)
    }
}

/// Begins a sentence about a time without a fault.
fn with_ping(median_ms: Option<f64>) -> String {
    median_ms.map_or(String::new(), |median| format!("البنق {}، و", ms(median)))
}

pub fn none_lost(median_ms: Option<f64>) -> String {
    format!("{}لم تضع أي حزمة إلى الإنترنت.", with_ping(median_ms))
}

fn lost_to(Lost { name, sent, lost }: &Lost) -> String {
    format!("ضاعت {} من {sent} إلى {}", packets(*lost), isolate(name))
}

pub fn a_few_lost(median_ms: Option<f64>, lost: &Lost) -> String {
    let begin = with_ping(median_ms);
    format!("{begin}{}، وهذا لا يكفي للحكم.", lost_to(lost))
}

/// The others answered as always.
pub fn one_server_lost(median_ms: Option<f64>, lost: &Lost) -> String {
    let begin = with_ping(median_ms);
    format!("{begin}{} وحده، فالسبب عنده لا في خطك.", lost_to(lost))
}

/// What this PC did at that time.
pub fn pc_then(load: &Load) -> String {
    /// Below that, it does not matter which program it was.
    const NOTABLE_KBPS: f64 = 1_000.0;
    let heaviest = load.heaviest.as_ref();
    let heaviest = heaviest.filter(|s| s.amount >= NOTABLE_KBPS);
    let program = heaviest.map_or(String::new(), |share| {
        format!("، وأكثر من استخدم النت {}", isolate(&share.program))
    });
    format!(
        "المعالج {}، والتحميل {}، والرفع {}{program}.",
        percent(load.cpu_pct.round()),
        rate(load.down_kbps),
        rate(load.up_kbps)
    )
}

// ---- moments of lag ---------------------------------------------------------------------------

/// The most likely reason for a moment at which the user felt lag, in one line.
pub fn moment(moment: &Moment) -> String {
    let Some(verdict) = &moment.verdict else {
        return "لحظة لاق، ولم تُحلَّل بعد".to_owned();
    };
    match &verdict.cause {
        Cause::Line { segments, .. } => match (&segments[..], verdict.level) {
            ([place], Level::Medium | Level::High) => {
                format!("لحظة لاق، والمشكلة {}", blame(*place))
            }
            (all, _) => format!("لحظة لاق، والسبب غير مؤكد. الأقرب {}", places(all)),
        },
        Cause::OwnTraffic => {
            let usage = verdict.facts.usage.as_ref();
            let (what, _) =
                usage.map_or(("تحميل", 0.0), |u| direction(u.down_kbps, u.up_kbps));
            format!("لحظة لاق، والأرجح أنها من {what} على جهازك")
        }
        Cause::Pc => "لحظة لاق، والأرجح أن السبب جهازك نفسه".to_owned(),
        Cause::Nothing => "لحظة لاق، والقياسات كانت سليمة".to_owned(),
        Cause::Unknown => "لحظة لاق بلا قياسات كافية".to_owned(),
    }
}

/// How sure that is, where it is a question.
pub fn sureness_of_moment(verdict: &Explanation) -> Option<Level> {
    let said = !matches!(verdict.cause, Cause::Nothing | Cause::Unknown);
    said.then_some(verdict.level)
}

/// What was measured around that moment, a sentence for each fact worth knowing.
pub fn facts(verdict: &Explanation) -> Vec<String> {
    let facts = &verdict.facts;
    let mut lines: Vec<String> = [pings(facts), reply_times(facts), game_packets(facts)]
        .into_iter()
        .flatten()
        .collect();
    lines.extend(facts.direction.map(one_way));
    if let Some(usage) = facts.usage.as_ref().filter(|u| u.part != Part::None) {
        lines.push(format!("كان هناك {}.", flow(usage)));
    }
    lines.extend(facts.load.as_ref().and_then(processors));
    if verdict.cause == Cause::Nothing {
        lines.push(match facts.receive_gap_ms {
            Some(..SHORT_GAP_MS) => {
                "فالأرجح أن السبب داخل السيرفر أو في اللعبة نفسها، لا في خطك."
            }
            Some(_) => "وهذا أقصر من أن نحكم على سببه.",
            None => "قد يكون السبب من سيرفر اللعبة أو من اللعبة نفسها. والانقطاع الأقصر من ربع ثانية قد يقع بين بنقين فلا يظهر.",
        }.to_owned());
    }
    lines
}

/// The game bridges shorter waits without a trace.
const SHORT_GAP_MS: u32 = 100;

/// What the game's own packets show.
fn game_packets(facts: &Facts) -> Option<String> {
    let (receive, send) = (facts.receive_gap_ms?, facts.send_gap_ms?);
    let long = |gap: u32| ms(f64::from(gap));
    Some(if send >= moment::HANG_MS {
        format!(
            "توقفت اللعبة نفسها عن الإرسال نحو {}، كأنها تجمّدت.",
            long(send)
        )
    } else if receive >= SHORT_GAP_MS {
        format!("انتظرت اللعبة حزمة من السيرفر حتى {}.", long(receive))
    } else {
        "وصلت حزم السيرفر وخرجت حزم اللعبة بانتظام.".to_owned()
    })
}

fn pings(facts: &Facts) -> Option<String> {
    let (sent, lost) = (facts.sent, facts.lost);
    match (lost, facts.lost_in_row) {
        _ if sent == 0 => None,
        (0, _) => Some("لم يضع أي بنق.".to_owned()),
        (1, _) => Some("ضاع بنق واحد فقط.".to_owned()),
        (_, 0 | 1) => Some(format!("ضاع {lost} من {sent} بنقًا، متفرقة.")),
        (_, row) if row == lost => Some(format!("ضاع {lost} من {sent} بنقًا، متتالية.")),
        (_, row) => Some(format!(
            "ضاع {lost} من {sent} بنقًا، وأطول انقطاع {row} متتالية."
        )),
    }
}

fn reply_times(facts: &Facts) -> Option<String> {
    let (usual, worst) = (facts.usual_ms?, facts.worst_ms?);
    Some(match worst - usual {
        ..20.0 => format!("بقي البنق قريبًا من المعتاد، {}.", ms(usual)),
        _ => format!("وصل البنق إلى {}، والمعتاد {}.", ms(worst), ms(usual)),
    })
}

fn processors(load: &Load) -> Option<String> {
    let culprit = load.culprit().map_or(String::new(), |name| {
        format!("، وأكثر ما يشغله غير اللعبة {}", isolate(name))
    });
    if load.stood_still() {
        let stood = ms(f64::from(load.late_ms));
        return Some(format!("تجمّد الجهاز نفسه نحو {stood}{culprit}."));
    }
    let busy = percent(load.cpu_pct.round());
    (load.cpu_pct >= 90.0).then(|| format!("كان المعالج مشغولًا بنسبة {busy}{culprit}."))
}

// ---- after a match ----------------------------------------------------------------------------

/// What a felt moment was, where it is clear that it is about one.
pub fn felt(verdict: Option<&Explanation>) -> String {
    let Some(verdict) = verdict else {
        return "لم تُحلَّل بعد".to_owned();
    };
    let facts = &verdict.facts;
    match &verdict.cause {
        Cause::Line { kind, segments, .. } => {
            let peak = facts.worst_ms.zip(facts.usual_ms);
            let peak = peak.filter(|(worst, usual)| worst - usual >= 20.0);
            let what = match (facts.receive_gap_ms, facts.lost_in_row, peak, kind) {
                (Some(gap), ..) if gap >= FELT_MS => {
                    format!("توقف الحزم حتى {}", ms(f64::from(gap)))
                }
                (_, 2, ..) => "ضياع حزمتين متتاليتين".to_owned(),
                (_, 3.., ..) => format!("ضياع {} متتالية", packets(facts.lost_in_row)),
                (_, _, Some((worst, _)), _) => format!("بنق وصل إلى {}", ms(worst)),
                (.., FaultKind::Delay) => "بطء للحظة".to_owned(),
                (.., FaultKind::Stall) => "توقف الحزم للحظة".to_owned(),
                _ => "ضياع حزم للحظة".to_owned(),
            };
            with_place(&what, segments, verdict.level)
        }
        Cause::OwnTraffic => {
            let use_of_line = facts
                .usage
                .as_ref()
                .map_or("تحميل على جهازك".to_owned(), own_use);
            format!("الخط مزدحم، والأرجح أن السبب {use_of_line}")
        }
        Cause::Pc => "الأرجح أن السبب جهازك نفسه".to_owned(),
        Cause::Nothing => "القياسات كانت سليمة".to_owned(),
        Cause::Unknown => "لا قياسات كافية".to_owned(),
    }
}

/// The one sentence about a match. `name` gives a device the name that the user knows it by.
pub fn conclusion(total: u32, outcome: &Outcome, name: impl Fn(Role) -> String) -> String {
    let lags = match total {
        1 => "لحظة لاق واحدة".to_owned(),
        2 => "لحظتا لاق".to_owned(),
        _ => format!("{total} {}", counted(total, "لحظات لاق", "لحظة لاق")),
    };
    match outcome {
        Outcome::Quiet => "لا لحظات لاق".to_owned(),
        Outcome::Unexplained { measured: true } => {
            let there = match total {
                1 => "فيها",
                2 => "فيهما",
                _ => "فيها كلها",
            };
            format!("{lags}، والقياسات كانت سليمة {there}")
        }
        Outcome::Unexplained { measured: false } => format!("{lags}، ولا قياسات كافية لمعرفة السبب"),
        Outcome::Single(culprits, Level::Low) => {
            let maybe: Vec<String> = culprits.iter().map(|c| origin(*c, &name)).collect();
            format!("{lags}، ومكانها غير مؤكد. الأقرب {}", maybe.join("، أو "))
        }
        Outcome::Single(culprits, _) => {
            let known: Vec<String> = culprits.iter().map(|c| origin(*c, &name)).collect();
            format!("{lags}، {}", known.join("، أو "))
        }
        Outcome::Mostly {
            culprit,
            count,
            level,
            others,
            ..
        } => {
            let origin = origin(*culprit, &name);
            let all = *count == total;
            let of_them = if total == 2 { "منهما" } else { "منها" };
            let most = match (level, all, total) {
                (Level::Low, true, 2) => format!("{lags}، والأقرب أنهما {origin}"),
                (Level::Low, true, _) => format!("{lags}، والأقرب أنها كلها {origin}"),
                (Level::Low, false, _) => {
                    let some = so_many(*count, false);
                    format!("{lags}، والأقرب أن {some} {of_them} {origin}")
                }
                (_, true, 2) => format!("{lags}، كلتاهما {origin}"),
                (_, true, _) => format!("{lags}، كلها {origin}"),
                (_, false, _) => format!("{lags}، {} {of_them} {origin}", so_many(*count, true)),
            };
            match others[..] {
                [(None, rest)] => format!("{most}، و{} {NO_REASON}", so_many(rest, true)),
                _ => most,
            }
        }
        Outcome::Various(_) => format!("{lags} من أماكن مختلفة"),
        Outcome::Unclear if total == 2 => format!("{lags}، ومكانهما غير مؤكد"),
        Outcome::Unclear => format!("{lags}، ومكانها غير مؤكد"),
    }
}

/// What helps to understand the conclusion.
pub fn more_on_lags(
    outcome: &Outcome,
    direction: Option<Direction>,
    name: impl Fn(Role) -> String,
) -> Vec<String> {
    const CABLE: Culprit = Culprit::Line(Segment::RouterProvider);
    let mut details = Vec::new();
    match outcome {
        Outcome::Quiet => {
            details.push("لم يظهر أي عطل في القياسات، ولم تضغط المفتاح.".to_owned());
        }
        Outcome::Unexplained { measured: true } => details.push(
            "قد يكون السبب من اللعبة نفسها أو من سيرفرها، أو انقطاعًا أقصر من أن يُقاس.".to_owned(),
        ),
        Outcome::Single(culprits, _) if culprits[..] == [CABLE] => {
            details.push(CABLE_OR_MIDDLE.to_owned());
        }
        Outcome::Mostly {
            culprit,
            level,
            weak,
            others,
            ..
        } => {
            details.extend((*culprit == CABLE).then(|| CABLE_OR_MIDDLE.to_owned()));
            if *weak && *level > Level::Low {
                details.push("قد لا تكفي لحظة وحدها، لكن تكرار المكان نفسه يرجّح السبب.".to_owned());
            }
            if others.iter().any(|(culprit, _)| culprit.is_some()) {
                details.push(format!("والباقي: {}.", origins(others, &name)));
            }
        }
        Outcome::Various(all) => details.push(format!("{}.", origins(all, &name))),
        _ => {}
    }
    details.extend(direction.map(one_way));
    details
}

const CABLE_OR_MIDDLE: &str = "أي من الكبل أو الراوتر الوسيط.";
const NO_REASON: &str = "بلا سبب ظاهر";

fn origins(origins: &Origins, name: &impl Fn(Role) -> String) -> String {
    let each = origins.iter().map(|(culprit, count)| {
        let origin = culprit.map_or(NO_REASON.to_owned(), |c| origin(c, name));
        format!("{} {origin}", so_many(*count, true))
    });
    each.collect::<Vec<_>>().join("، و")
}

pub const WHOLE_SESSION: &str =
    "حُلّلت جلسة اللعب كلها مرة واحدة، لأن بداية المباراة ونهايتها لا تُعرفان بدون خدمة توقيت الحزم.";

/// The game server fell silent so many times while everything else was fine.
pub fn silent_server(times: u32) -> String {
    let times = format!("{times} {}", counted(times, "مرات", "مرة"));
    format!("سكت السيرفر {times} للحظات والبنق سليم. قد يكون هذا طبعه، فلم يُحسب من اللاق.")
}

/// The processor was busy for this share of the time.
pub fn busy_pc(share: f64) -> String {
    let share = percent((share * 100.0).round());
    format!("كان المعالج شبه ممتلئ في نحو {share} من الوقت، وهذا وحده قد يبطئ اللعبة.")
}

pub fn missing(ms: i64) -> String {
    let minutes = match (ms as f64 / 60_000.0).round() as u32 {
        0 | 1 => "دقيقة".to_owned(),
        2 => "دقيقتين".to_owned(),
        n => format!("{n} {}", counted(n, "دقائق", "دقيقة")),
    };
    format!("لا توجد بيانات عن {minutes} من هذا الوقت.")
}

/// Completes "so many of them are ...".
fn origin(culprit: Culprit, name: &impl Fn(Role) -> String) -> String {
    use Segment::{MiddleProvider, PcRouter, RouterMiddle, RouterProvider};
    let between = |a: String, b: Role| format!("بين {a} و{}", definite(&name(b)));
    let device = |role| definite(&name(role));
    match culprit {
        Culprit::Line(PcRouter) => between(THIS_PC.to_owned(), Role::Router),
        Culprit::Line(RouterMiddle) => between(device(Role::Router), Role::Middle),
        Culprit::Line(MiddleProvider) => between(device(Role::Middle), Role::Provider),
        Culprit::Line(RouterProvider) => between(device(Role::Router), Role::Provider),
        Culprit::Line(place) => blame(place).to_owned(),
        Culprit::OwnTraffic => "بسبب تحميل أو رفع على جهازك".to_owned(),
        Culprit::Pc => "بسبب جهازك نفسه".to_owned(),
    }
}

/// A Latin name gets the Arabic article.
fn definite(name: &str) -> String {
    match name.starts_with(|c: char| c.is_alphabetic() && !c.is_ascii()) {
        true => name.to_owned(),
        false => format!("الـ{}", isolate(name)),
    }
}

/// So many moments of lag, which are feminine in Arabic.
fn so_many(count: u32, subject: bool) -> String {
    match (count, subject) {
        (1, _) => "واحدة".to_owned(),
        (2, true) => "اثنتان".to_owned(),
        (2, false) => "اثنتين".to_owned(),
        _ => count.to_string(),
    }
}

/// The form of a noun after a number of three and more.
fn counted(count: u32, few: &'static str, many: &'static str) -> &'static str {
    match count % 100 {
        3..=10 => few,
        _ => many,
    }
}

// ---- the list of events -----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Fault,
    /// The user felt lag.
    Lag,
    /// A period without data.
    Gap,
}

/// One line in the list of events.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventRow {
    pub kind: EventKind,
    /// The time to look at for this one and no other.
    pub at: i64,
    pub start: i64,
    /// The same as the start for a moment, and nothing for what still goes on.
    pub end: Option<i64>,
    pub text: String,
    pub details: Vec<String>,
    /// How sure the text is, where that is a question.
    pub level: Option<Level>,
}

/// The latest events, newest first.
pub fn events(store: &Store, limit: u32) -> store::Result<Vec<EventRow>> {
    let faults = store.incidents(limit)?.into_iter().map(|i| {
        let (text, level) = incident(&i);
        EventRow {
            kind: EventKind::Fault,
            at: i.focus(),
            start: i.start,
            end: i.end,
            text,
            details: Vec::new(),
            level: Some(level),
        }
    });
    let gaps = store.gaps(limit)?.into_iter().map(|g| EventRow {
        kind: EventKind::Gap,
        at: (g.start + g.end) / 2,
        start: g.start,
        end: Some(g.end),
        text: gap(g.reason).to_owned(),
        details: Vec::new(),
        level: None,
    });
    let moments = store.moments(limit)?.into_iter().map(|m| {
        let verdict = m.verdict.as_ref();
        EventRow {
            kind: EventKind::Lag,
            at: m.at,
            start: m.at,
            end: Some(m.at),
            text: moment(&m),
            details: verdict.map(facts).unwrap_or_default(),
            level: verdict.and_then(sureness_of_moment),
        }
    });
    let mut rows: Vec<EventRow> = faults.chain(gaps).chain(moments).collect();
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
    use crate::sim::{targets, Fault, World, GAME, SERVER_A};

    fn after(faults: &[Fault], seconds: f64) -> Headline {
        let mut world = World::new(7, targets(false, true));
        world.run(120.0);
        world.net.faults.extend(faults);
        world.run(seconds);
        headline(&world.engine.snapshot())
    }

    #[test]
    fn short_times_are_told_like_on_the_path() {
        let said = |value| ms(value).replace(['\u{2066}', '\u{2069}'], "");
        assert_eq!(said(0.0), "0 ms");
        assert_eq!(said(4.62), "4.6 ms");
        assert_eq!(said(5.0), "5 ms");
        assert_eq!(said(9.97), "10 ms");
        assert_eq!(said(40.5), "41 ms");
        assert_eq!(said(100.0), "100 ms");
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
    fn the_games_own_packets_have_their_sentences() {
        let playing = |faults: &[Fault], seconds: f64| {
            let mut world = World::new(7, targets(false, true));
            world.engine.set_mode(world.now, Mode::Match);
            world.play(Some(GAME));
            world.run(120.0);
            world.net.faults.extend(faults);
            world.run(seconds);
            headline(&world.engine.snapshot())
        };
        let said = playing(&[], 10.0);
        assert_eq!(said.details, ["الطريق سليم من جهازك إلى سيرفر اللعبة."]);

        let said = playing(&[Fault::ServerStalls(2_000, 500)], 30.0);
        assert_eq!(said.title, "المشكلة من سيرفر اللعبة أو طريقه");
        assert_eq!(
            said.details,
            ["تتوقف حزم السيرفر للحظات، وأطولها \u{2066}528 ms\u{2069}، بينما يرد باقي النت بلا ضياع."]
        );

        let said = playing(&[Fault::LossUp(Segment::RouterProvider, 0.3)], 30.0);
        assert_eq!(said.title, "المشكلة من الكبل أو الراوتر الوسيط");
        assert!(said.details[1].starts_with("الضائع هو ما يرسله جهازك"));
        let said = playing(&[Fault::LossDown(Segment::RouterProvider, 0.3)], 60.0);
        assert!(said.details[1].starts_with("الضائع هو ما يصل إلى جهازك"));

        let said = playing(&[Fault::SkipsPings(Role::Game, 0.5)], 60.0);
        assert_eq!(said.title, "ممتاز");
        assert!(
            said.details[1].contains("لكن حزمه تصل بانتظام"),
            "{said:#?}"
        );

        let said = playing(&[Fault::PingsBlocked], 30.0);
        assert_eq!(said.title, "القياس محجوب، والنت يعمل");
        assert!(
            said.details[1].starts_with("حزم سيرفر اللعبة تصل"),
            "{said:#?}"
        );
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

    fn usage(part: Part, exact: bool) -> Usage {
        Usage {
            down_kbps: 42_300.0,
            up_kbps: 800.0,
            program: Some("steam.exe".to_owned()),
            exact,
            part,
        }
    }

    #[test]
    fn a_slow_line_is_put_down_to_this_pc_only_with_reason() {
        let mut world = World::new(7, targets(false, true));
        world.load = Some(Load {
            down_kbps: 200.0,
            ..Load::default()
        });
        world.run(120.0);
        world.net.faults = vec![Fault::Delay(Segment::RouterProvider, 90.0)];
        world.run(20.0);
        let said = headline(&world.engine.snapshot());
        assert!(said.details[1].contains("جهازًا آخر"), "{said:#?}");
        assert_eq!(said.details[2], OTHERS);

        let mut snapshot = world.engine.snapshot();
        let finding = snapshot.finding.as_mut().unwrap();
        assert_eq!(finding.level, Level::High);
        finding.usage = Some(usage(Part::Cause, false));
        let finding = finding.clone();
        let said = headline(&snapshot);
        assert_eq!(said.title, "الخط مزدحم، والسبب تحميل على جهازك");
        assert_eq!(said.level, Some(Level::Medium), "that is only a good guess");
        let said = said.details;
        assert_eq!(
            said[1],
            format!(
                "بدأ هذا مع تحميل على جهازك بنحو {}، غالبًا من {}.",
                isolate("42 Mbps"),
                isolate("steam.exe")
            )
        );
        assert_eq!(said[2], OTHERS);
        let measured = FindingView {
            usage: Some(usage(Part::Cause, true)),
            ..finding
        };
        assert!(!explain(&measured)[1].contains("غالبًا"));
    }

    #[test]
    fn an_incident_tells_that_it_was_homemade() {
        let mut world = World::new(7, targets(false, true));
        world.load = Some(Load::default());
        world.run(120.0);
        world.load = Some(Load {
            up_kbps: 9_000.0,
            ..Load::default()
        });
        world.run_with(Fault::Delay(Segment::RouterProvider, 90.0), 30.0);
        world.load = Some(Load::default());
        world.run(30.0);
        let incidents: Vec<_> = world.incidents.values().map(incident).collect();
        assert_eq!(incidents.len(), 1, "{incidents:#?}");
        let (said, level) = &incidents[0];
        assert!(said.contains("والسبب رفع على جهازك"), "{said}");
        assert_eq!(*level, Level::Medium);
    }

    #[test]
    fn a_moment_of_lag_gets_one_reason_and_its_facts() {
        let mut world = World::new(7, targets(false, true));
        world.net.stray_loss = 0.0;
        world
            .engine
            .set_mode(world.now, crate::schedule::Mode::Match);
        let tell = |world: &mut World| {
            let at = world.now.wall;
            world.mark();
            world.run(40.0);
            let said = world.moments[&at].clone();
            (moment(&said), facts(said.verdict.as_ref().unwrap()))
        };
        world.run(120.0);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة لاق، والقياسات كانت سليمة");
        assert_eq!(why[0], "لم يضع أي بنق.");
        assert!(why[1].starts_with("بقي البنق قريبًا"), "{why:#?}");
        assert!(why[2].contains("ربع ثانية"), "{why:#?}");

        world.run_with(Fault::Cut(Segment::Provider), 1.8);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة لاق، والمشكلة من المزوّد");
        assert!(why[0].contains("متتالية"), "{why:#?}");

        world.run_with(Fault::Delay(Segment::Game, 160.0), 5.0);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة لاق، والمشكلة من سيرفر اللعبة أو طريقه");
        assert!(why[1].starts_with("وصل البنق إلى"), "{why:#?}");

        world.load = Some(Load {
            cpu_pct: 99.0,
            ..Load::default()
        });
        world.run(20.0);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة لاق، والأرجح أن السبب جهازك نفسه");
        assert!(why.last().unwrap().contains("المعالج مشغولًا"), "{why:#?}");
    }

    #[test]
    fn counted_words_follow_arabic_grammar() {
        assert_eq!(packets(1), "حزمة واحدة");
        assert_eq!(packets(2), "حزمتان");
        assert_eq!(packets(7), "7 حزم");
        assert_eq!(packets(12), "12 حزمة");
    }
}
