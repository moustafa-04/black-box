//! Every sentence the app says about the network, in both languages and in one place.

use crate::advice::{advise, Source};
use crate::diagnosis::{FaultKind, Hint, Level, Note, Segment};
use crate::engine::{FindingView, Snapshot, State, Wavers};
use crate::incident::Incident;
use crate::language::{current, Language};
use crate::line::{self, Line};
use crate::model::{GapReason, LinkState, Medium, Role, Target, TargetId};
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
use crate::{tr, trf};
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
            tr!("لا توجد بيانات بعد", "No data yet").to_owned(),
            Tone::Waiting,
            vec![match snapshot.link.state {
                LinkState::Down | LinkState::NoGateway => {
                    tr!("جهازك لم يتصل بالشبكة بعد. يحتاج هذا لحظات بعد التشغيل أو السكون.", "Your PC is not on the network yet. This can take a moment after startup or sleep.")
                }
                _ => tr!("ننتظر أول رد من الشبكة. هذا لا يعني أن الإنترنت مقطوع.", "Waiting for the first reply from the network. This doesn't mean the internet is down."),
            }
            .to_owned()],
        ),
        (State::Disconnected, _) => {
            let (title, detail) = match snapshot.link.state {
                LinkState::NoGateway => (
                    tr!("الراوتر لم يعطِ جهازك عنوانًا", "The router didn't give your PC an address"),
                    tr!("جهازك موصول، لكنه بلا عنوان على الشبكة. جرّب إعادة تشغيل الراوتر.", "Your PC is connected but doesn't have a network address. Try restarting the router."),
                ),
                _ => (
                    tr!("جهازك غير متصل بالشبكة", "Your PC is not connected to the network"),
                    tr!("الكبل مفصول، أو الراوتر مطفأ، أو الواي فاي متوقف.", "The cable is unplugged, the router is off, or Wi-Fi is turned off."),
                ),
            };
            (title.to_owned(), Tone::Bad, vec![detail.to_owned()])
        }
        (State::PingBlocked, _) => (
            tr!("القياس محجوب، والإنترنت يعمل", "Monitoring is blocked, but the internet works").to_owned(),
            Tone::Doubt,
            std::iter::once(tr!("تُفتح مواقع الويب بينما لا تمر طلبات ping، لذلك لا يمكن الحكم على الخط.", "Websites load but pings don't get through, so the line can't be judged."))
                .map(str::to_owned)
                .chain(snapshot.server.as_ref().map(still_heard))
                .collect(),
        ),
        (State::SignIn, _) => (
            tr!("الشبكة تطلب تسجيل الدخول", "This network wants you to sign in").to_owned(),
            Tone::Doubt,
            vec![
                tr!("افتح المتصفح وأكمل ما تطلبه الصفحة، كما في الفنادق والمقاهي. وفي البيت قد يعني هذا أن اشتراكك انتهى.", "Open your browser and complete the page that appears, as in hotels and cafés. At home it may mean that your subscription has expired.").to_owned(),
                tr!("خطك نفسه يعمل، لذلك لا يُسجَّل هذا انقطاعًا.", "The line itself works, so this isn't recorded as an outage.").to_owned(),
            ],
        ),
        (State::Problem, Some(finding)) => (problem(finding), Tone::Bad, explain(finding)),
        (State::Uncertain, Some(finding)) => (tr!("غير مؤكد", "Uncertain").to_owned(), Tone::Doubt, doubt(finding)),
        (State::Settling, Some(finding)) => {
            let title = match finding.kind {
                FaultKind::Outage => tr!("عاد الإنترنت للتو", "The internet just came back"),
                _ => tr!("زالت المشكلة للتو", "The problem just cleared up"),
            };
            (title.to_owned(), Tone::Doubt, settling(finding))
        }
        (State::Healthy, _) => (
            tr!("ممتاز", "Excellent").to_owned(),
            Tone::Good,
            vec![match snapshot.server {
                Some(_) => tr!("الطريق سليم من جهازك إلى خادم اللعبة.", "The connection from your PC to the game server is healthy."),
                None => tr!("الطريق سليم من جهازك إلى الإنترنت.", "The connection from your PC to the internet is healthy."),
            }
            .to_owned()],
        ),
        _ => (
            tr!("نقيس الآن", "Measuring now").to_owned(),
            Tone::Waiting,
            vec![tr!("نحتاج بضع ثوانٍ قبل الحكم.", "This takes a few seconds.").to_owned()],
        ),
    };
    if snapshot.state == State::Healthy {
        details.extend(snapshot.wavers.map(wavers));
    }
    if snapshot.link.medium == Medium::Tunnel && snapshot.state != State::Disconnected {
        details.push(
            tr!("جهازك متصل عبر VPN، فلا يظهر إلا الطريق الذي يمر به. أوقفه لتعرف مكان المشكلة بدقة.", "Your PC is connected through a VPN, so only the route through it is visible. Turn it off to pinpoint a problem.")
                .to_owned(),
        );
    }
    let playing = snapshot.mode == Mode::Match;
    if let Some(load) = snapshot.strained.as_ref().filter(|_| playing) {
        details.push(strained(load));
    }
    if snapshot.gateway_changed && snapshot.state != State::Disconnected {
        details.push(
            tr!("جهازك يستخدم الآن راوترًا أو VPN غير الذي حفظته، فأعد فحص المسار إذا كان التغيير دائمًا.", "Your PC is now using a different router or VPN than the one you saved. If this is permanent, check the route again.")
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
    trf!("حزم خادم اللعبة تصل، وأطول انتظار بين حزمتين في آخر دقيقة {longest}.", "Packets from the game server are arriving. The longest gap in the last minute was {longest}.")
}

fn strained(load: &Load) -> String {
    let culprit = load.culprit().map_or(String::new(), |name| {
        trf!(
            "، وأكثر ما يشغله غير اللعبة {}",
            ", mostly because of {}, not counting the game",
            isolate(name)
        )
    });
    if load.stood_still() {
        return trf!(
            "تجمّد جهازك نفسه قبل لحظات{culprit}، وهذا يبدو كالتأخّر.",
            "Your PC itself froze moments ago{culprit}. That feels like lag."
        );
    }
    let busy = percent(load.cpu_pct.round());
    trf!(
        "المعالج في جهازك مشغول بنسبة {busy}{culprit}، وقد تشعر بتأخّر بسببه حتى والإنترنت سليم.",
        "Your CPU is at {busy}{culprit}. This can feel like lag even when the internet is fine."
    )
}

fn problem(finding: &FindingView) -> String {
    if finding.kind == FaultKind::Dns && finding.added_ms.is_some() {
        return tr!(
            "المواقع تُفتح ببطء، والمشكلة من الـDNS",
            "Websites are slow to open because of a DNS problem"
        )
        .to_owned();
    }
    if finding.kind == FaultKind::Dns {
        return tr!(
            "المواقع لا تُفتح، والمشكلة من الـDNS",
            "Websites won't load because of a DNS problem"
        )
        .to_owned();
    }
    if let Some(usage) = finding.own_traffic() {
        return trf!(
            "الخط مزدحم، والسبب {}",
            "The line is congested by {}",
            own_use(usage)
        );
    }
    let outage = (finding.kind == FaultKind::Outage).then_some(match finding.restless {
        true => tr!("الإنترنت يتقطع", "Your internet keeps dropping"),
        false => tr!("الإنترنت مقطوع", "Your internet is down"),
    });
    match (known_place(finding), outage) {
        (Some(place), None) => trf!("المشكلة {}", "The problem is {}", blame(place)),
        (Some(place), Some(outage)) => trf!(
            "{outage}، والمشكلة {}",
            "{outage}, and the problem is {}",
            blame(place)
        ),
        (None, None) => tr!(
            "توجد مشكلة، ومكانها غير مؤكد",
            "There's a problem, but the location is uncertain"
        )
        .to_owned(),
        (None, Some(outage)) => trf!(
            "{outage}، والمكان غير مؤكد",
            "{outage}, but the location is uncertain"
        ),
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
        Segment::PcRouter => tr!("بين جهازك والراوتر", "between your PC and the router"),
        Segment::RouterProvider => match line::current() {
            Line::Unknown => tr!("في الخط إلى المزوّد", "on the line to the provider"),
            Line::Fiber => tr!("في خط الألياف", "on the fiber line"),
            Line::Dsl => tr!("في خط الهاتف (DSL)", "on the phone line (DSL)"),
            Line::Coax => tr!("في خط الكيبل", "on the cable line"),
            Line::Mobile => tr!(
                "في شبكة الجوال أو إشارتها",
                "in the mobile network or its signal"
            ),
            Line::Satellite => tr!("في وصلة القمر الصناعي", "on the satellite link"),
            Line::Radio => tr!(
                "في الوصلة اللاسلكية إلى المزوّد",
                "on the radio link to the provider"
            ),
            Line::Cable => tr!(
                "من الكبل أو الراوتر الوسيط",
                "in the cable or the middle router"
            ),
        },
        Segment::RouterMiddle => tr!(
            "بين الراوتر والراوتر الوسيط",
            "between the router and the middle router"
        ),
        Segment::MiddleProvider => tr!(
            "بين الراوتر الوسيط وجهاز المزوّد",
            "between the middle router and the provider gateway"
        ),
        Segment::Provider => tr!("من المزوّد", "at the provider"),
        Segment::Game => tr!(
            "من خادم اللعبة أو طريقه",
            "at the game server or on the way to it"
        ),
        Segment::Dns => tr!("من خدمة أسماء المواقع (DNS)", "with the DNS server"),
    }
}

fn places(segments: &[Segment]) -> String {
    let list: Vec<&str> = segments.iter().map(|s| blame(*s)).collect();
    list.join(tr!("، أو ", ", or "))
}

fn explain(finding: &FindingView) -> Vec<String> {
    let mut details = Vec::new();
    if let (FaultKind::Dns, Some(took)) = (finding.kind, finding.added_ms) {
        details.push(trf!(
            "الخط سليم، لكن خادم أسماء المواقع يحتاج نحو {} ليرد. لا يؤثر هذا في اللعب بعد أن يبدأ.",
            "The line is fine, but the DNS server takes about {} to respond. This doesn't affect a game once it's running.",
            ms(took)
        ));
        return details;
    }
    if finding.kind == FaultKind::Dns {
        details.push(
            tr!("الخط سليم، لكن خادم أسماء المواقع لا يرد. جرّب إعادة تشغيل الراوتر أو تغيير الـDNS.", "The line is fine, but the DNS server isn't responding. Try restarting the router or switching to another DNS server.")
                .to_owned(),
        );
        return details;
    }
    details.push(match finding.kind {
        _ if finding.restless => restless(finding),
        FaultKind::Outage => tr!(
            "لا يصل أي رد من بعد هذه النقطة.",
            "Nothing beyond this point is responding."
        )
        .to_owned(),
        FaultKind::Delay => slow(finding),
        FaultKind::LargeLoss => trf!(
            "تضيع {} من الحزم الكبيرة بينما تصل الصغيرة.",
            "{} of large packets are lost, while small ones get through.",
            percent(finding.share_pct)
        ),
        FaultKind::Stall => stalls(finding),
        _ => trf!(
            "تضيع {} من الحزم.",
            "{} of packets are lost.",
            percent(finding.share_pct)
        ),
    });
    details.extend(finding.direction.map(one_way));
    if let Some(usage) = finding.own_traffic() {
        details.extend(own_traffic(usage));
        return details;
    }
    if known_place(finding).is_none() {
        details.push(trf!(
            "الأقرب أنها {}.",
            "It's most likely {}.",
            places(&finding.segments)
        ));
        return details;
    }
    use Segment::{Game, MiddleProvider, Provider, RouterProvider};
    let slow = finding.kind == FaultKind::Delay;
    let flaps = finding.kind == FaultKind::Outage && finding.restless;
    let hint = match (finding.hint, &finding.segments[..]) {
        (Some(Hint::Wifi), _) => Some(tr!("جهازك على الواي فاي، وقد تكون الإشارة هي السبب.", "Your PC is on Wi-Fi, and the signal may be the cause.")),
        (_, [Provider | Game]) if flaps => None,
        _ if flaps => Some(tr!("هذا يشبه كبلًا مرتخيًا، أو جهازًا على الطريق يعيد التشغيل.", "This looks like a loose cable, or a device along the route that keeps restarting.")),
        (Some(Hint::Cut), [RouterProvider | MiddleProvider]) => {
            Some(tr!("قد يكون الكبل مفصولًا، أو الراوتر الوسيط أو جهاز المزوّد نفسه مطفأً.", "The cable may be unplugged, or the middle router or provider gateway may be off."))
        }
        (Some(Hint::WeakLink), [Provider | Game]) | (Some(Hint::Congestion), [Game]) => None,
        (Some(Hint::WeakLink), _) => {
            Some(tr!("الحزم تضيع دون أن يزيد زمن الاستجابة، وهذا يشبه كبلًا أو طرف كبل ضعيفًا.", "Packets are lost without higher latency. This looks like a weak cable or connector."))
        }
        // The provider's own queue is where a large download at home piles up.
        (Some(Hint::Congestion), [Provider]) => {
            Some(tr!("هذا يشبه ازدحامًا، إما عند المزوّد أو من تنزيل كبير في البيت.", "This looks like congestion, either at the provider or from a large download at home."))
        }
        (Some(Hint::Congestion), _) if slow => {
            Some(tr!("هذا يشبه ضغطًا على الخط من تنزيل أو من أجهزة أخرى في البيت.", "This looks like congestion from a download or other devices at home."))
        }
        (Some(Hint::Congestion), _) => {
            Some(tr!("زمن الاستجابة مرتفع أيضًا، وهذا يشبه ضغطًا على الخط من تنزيل أو من أجهزة أخرى في البيت.", "Latency is up too. This looks like congestion from a download or other devices at home."))
        }
        _ => None,
    };
    let hint = match &finding.segments[..] {
        [RouterProvider | MiddleProvider] => of_line(finding.hint, flaps).or(hint),
        _ => hint,
    };
    let congested = finding.hint == Some(Hint::Congestion);
    match finding.usage.as_ref().filter(|_| congested) {
        Some(usage) => details.extend(own_traffic(usage)),
        None => details.extend(hint.map(str::to_owned)),
    }
    details
}

/// What to look at when a line of this kind is in trouble. There is nothing special to say about a
/// network cable, or when nobody has said what kind it is and it only wavers.
fn of_line(hint: Option<Hint>, flaps: bool) -> Option<&'static str> {
    use Line::*;
    let cut = flaps || hint == Some(Hint::Cut);
    Some(match (line::current(), hint) {
        (Cable, _) => return None,
        (Unknown, _) if cut => tr!("تحقّق من أضواء الراوتر أو المودم ومن الكبل الواصل إليه. إن كانت سليمة فالأقرب أن العطل عند المزوّد.", "Check the lights on the router or modem and the cable going into it. If they look fine, the fault is most likely on the provider's side."),
        (Fiber, _) if cut => tr!("تحقّق من ضوء PON أو LOS على جهاز الألياف. إن كان أحمر أو يومض فالخط نفسه مقطوع، وإصلاحه على المزوّد.", "Check the PON or LOS light on the fiber box. If it's red or blinking, the line itself is down and the provider has to fix it."),
        (Dsl, _) if cut => tr!("تحقّق من ضوء DSL على الراوتر ومن سلك الهاتف. إن كان الضوء يومض فالراوتر يحاول الاتصال من جديد.", "Check the DSL light on the router and the phone cord. If the light is blinking, the router is trying to reconnect."),
        (Coax, _) if cut => tr!("تحقّق من ضوء Online على المودم، ومن أن طرف الكيبل مشدود جيدًا.", "Check the Online light on the modem, and make sure the cable connector is tight."),
        (Mobile, _) if cut => tr!("قد تكون الإشارة ضعفت، أو توقف البرج، أو انتهت الباقة.", "The signal may be too weak, the tower may be down, or the data plan may be used up."),
        (Satellite, _) if cut => tr!("قد يحجب شيء السماء عن الطبق، مثل شجرة أو مطر غزير أو ثلج.", "Something may be blocking the dish's view of the sky, such as a tree, heavy rain or snow."),
        (Radio, _) if cut => tr!("قد يكون الهوائي بلا كهرباء أو تحرّك من مكانه، أو توقف البرج.", "The antenna may have lost power or moved, or the tower may be down."),
        (Unknown, Some(Hint::WeakLink)) => tr!("تضيع الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه خطًا ضعيفًا أو طرف كبل مرتخيًا.", "Packets are lost without higher latency. This looks like a weak line or a loose connector."),
        (Fiber, Some(Hint::WeakLink)) => tr!("تضيع الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه سلك ألياف مثنيًا أو طرفًا متسخًا، أو كبلًا ضعيفًا بين جهاز الألياف والراوتر.", "Packets are lost without higher latency. This looks like a bent fiber or a dirty connector, or a weak cable between the fiber box and the router."),
        (Dsl, Some(Hint::WeakLink)) => tr!("تضيع الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه تشويشًا على سلك الهاتف أو فلترًا ضعيفًا.", "Packets are lost without higher latency. This looks like noise on the phone line or a bad filter."),
        (Coax, Some(Hint::WeakLink)) => tr!("تضيع الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه طرفًا مرتخيًا أو موزّعًا ضعيفًا على الكيبل.", "Packets are lost without higher latency. This looks like a loose connector or a bad splitter on the cable."),
        (Mobile, Some(Hint::WeakLink)) => tr!("تضيع الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه إشارة ضعيفة. جرّب الجهاز قرب نافذة.", "Packets are lost without higher latency. This looks like a weak signal. Try the device near a window."),
        (Satellite, Some(Hint::WeakLink)) => tr!("تضيع الحزم أكثر من المعتاد في الأقمار الصناعية. قد يحجب شيء جزءًا من السماء عن الطبق.", "More packets are lost than is normal for satellite. Something may be blocking part of the dish's view of the sky."),
        (Radio, Some(Hint::WeakLink)) => tr!("تضيع الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه إشارة ضعيفة أو هوائيًا تحرّك من مكانه.", "Packets are lost without higher latency. This looks like a weak signal or an antenna that has moved."),
        (Mobile | Satellite | Radio, Some(Hint::Congestion)) => tr!("زمن الاستجابة أعلى من معتاده، وهذا يشبه ازدحامًا، إما عند المزوّد أو من تنزيل في البيت.", "Latency is higher than usual for this line. This looks like congestion, either at the provider or from a download at home."),
        _ => return None,
    })
}

/// What a healthy line does all the time, so that nobody wonders about the numbers.
fn wavers(wavers: Wavers) -> String {
    let by = ms(f64::from(wavers.us) / 1000.0);
    if wavers.at_home {
        return trf!(
            "الواي فاي عندك يتذبذب عادةً بنحو {by}. الكبل أثبت في اللعب.",
            "Your Wi-Fi usually fluctuates by about {by}. A cable is steadier for gaming."
        );
    }
    if line::current().is_wireless() {
        return trf!(
            "خطك يتذبذب عادةً بنحو {by}، وهذا طبيعي في هذا النوع من الاتصال.",
            "Your line usually fluctuates by about {by}, which is normal for this type of connection."
        );
    }
    trf!("خطك يتذبذب عادةً بنحو {by} حتى وهو سليم، لذلك لا يُحسب هذا عطلًا.", "Your line usually fluctuates by about {by} even when nothing is wrong, so this isn't counted as a fault.")
}

/// What this PC has to do with a line that is slow now.
fn own_traffic(usage: &Usage) -> [String; 2] {
    match usage.part {
        Part::Cause => [trf!("بدأ هذا مع {}.", "It started with {}.", flow(usage)), others().to_owned()],
        Part::None => [
            tr!("جهازك لا يكاد يستخدم الإنترنت الآن، فقد يكون السبب جهازًا آخر في البيت.", "Your PC is barely using the internet right now, so another device at home may be the cause.").to_owned(),
            others().to_owned(),
        ],
        Part::Unclear => [
            trf!("يوجد الآن {}، لكن لا يظهر إن كان هو السبب.", "There's {} right now, but it's unclear whether that's the cause.", flow(usage)),
            others().to_owned(),
        ],
    }
}

fn others() -> &'static str {
    tr!(
        "استهلاك الأجهزة الأخرى لا يظهر هنا.",
        "Usage by other devices isn't visible here."
    )
}

/// The game server's own packets stop for moments.
fn stalls(finding: &FindingView) -> String {
    let longest = finding.stall_ms.map_or(String::new(), |stall| {
        trf!("، وأطولها {}", ", for up to {}", ms(f64::from(stall)))
    });
    trf!("تتوقف حزم الخادم للحظات{longest}، بينما يرد باقي الإنترنت بلا ضياع.", "The server's packets keep stalling{longest}, while the rest of the internet responds without loss.")
}

/// Which of the two is lost: what this PC sends, or what comes to it.
fn one_way(direction: Direction) -> String {
    match direction {
        Direction::Upload => {
            tr!("الضائع هو ما يرسله جهازك، لا ما يصل إليه. وهذا يجعلك ترتد إلى الخلف في اللعبة، لأن الخادم لا يستلم كل حركاتك.", "Packets are lost on the way out of your PC, not on the way in. This causes rubber banding, because the server misses some of your moves.")
        }
        Direction::Download => tr!("الضائع هو ما يصل إلى جهازك، لا ما يرسله.", "Packets are lost on the way in to your PC, not on the way out."),
    }
    .to_owned()
}

/// How this PC uses the line, and with which program.
fn flow(usage: &Usage) -> String {
    let (what, kbps) = direction(usage.down_kbps, usage.up_kbps);
    let program = match (&usage.program, usage.exact) {
        (Some(name), true) => trf!(" من {}", " by {}", isolate(name)),
        (Some(name), false) => trf!("، غالبًا من {}", ", probably by {}", isolate(name)),
        (None, _) => String::new(),
    };
    trf!(
        "{what} على جهازك بنحو {}{program}",
        "{what} on your PC at about {}{program}",
        rate(kbps)
    )
}

fn direction(down_kbps: f64, up_kbps: f64) -> (&'static str, f64) {
    if down_kbps >= up_kbps {
        (tr!("تنزيل", "a download"), down_kbps)
    } else {
        (tr!("رفع", "an upload"), up_kbps)
    }
}

fn rate(kbps: f64) -> String {
    isolate(&format!("{} Mbps", amount(kbps / 1000.0)))
}

fn doubt(finding: &FindingView) -> Vec<String> {
    let seen = match finding.kind {
        FaultKind::Delay => slow(finding),
        FaultKind::Stall => stalls(finding),
        _ => trf!(
            "تضيع {} من الحزم.",
            "{} of packets are lost.",
            percent(finding.share_pct)
        ),
    };
    vec![
        seen,
        trf!(
            "الدليل ما زال ضعيفًا. الأقرب أن المشكلة {}.",
            "The evidence is still weak. The problem is most likely {}.",
            places(&finding.segments)
        ),
    ]
}

/// What it is like when it keeps stopping and coming back.
fn restless(finding: &FindingView) -> String {
    let lost = percent(finding.share_pct);
    match (finding.kind, finding.added_ms) {
        (FaultKind::Outage, _) => {
            trf!(
                "ينقطع الإنترنت ثم يعود بعد ثوانٍ، وتضيع بسبب ذلك {lost} من الحزم.",
                "The internet drops and comes back within seconds, losing {lost} of packets."
            )
        }
        (FaultKind::Loss, _) => {
            trf!(
                "تأتي المشكلة وتذهب، وتضيع بسببها {lost} من الحزم.",
                "The problem comes and goes, losing {lost} of packets."
            )
        }
        (FaultKind::LargeLoss, _) => {
            trf!(
                "تأتي المشكلة وتذهب، وتضيع بسببها {lost} من الحزم الكبيرة.",
                "The problem comes and goes, losing {lost} of large packets."
            )
        }
        (FaultKind::Stall, _) => trf!(
            "تأتي المشكلة وتذهب. {}",
            "The problem comes and goes. {}",
            stalls(finding)
        ),
        (_, Some(added)) => {
            trf!(
                "تأتي المشكلة وتذهب، ويتأخر الرد حينها بنحو {}.",
                "The problem comes and goes, delaying replies by about {}.",
                ms(added)
            )
        }
        _ => tr!("تأتي المشكلة وتذهب.", "The problem comes and goes.").to_owned(),
    }
}

/// What is said right after a fault has stopped.
fn settling(finding: &FindingView) -> Vec<String> {
    vec![
        match (finding.own_traffic(), known_place(finding)) {
            (Some(usage), _) => trf!(
                "كان الخط مزدحمًا، والسبب {}.",
                "The line was congested by {}.",
                flow(usage)
            ),
            (None, Some(place)) => trf!("كانت المشكلة {}.", "The problem was {}.", blame(place)),
            (None, None) => trf!(
                "لم يكن مكان المشكلة مؤكدًا. الأقرب أنها كانت {}.",
                "The location was uncertain. The problem was most likely {}.",
                places(&finding.segments)
            ),
        },
        tr!(
            "ننتظر بضع ثوانٍ قبل أن نقول إن الإنترنت سليم.",
            "Waiting a few more seconds to be sure the internet is fine."
        )
        .to_owned(),
    ]
}

fn slow(finding: &FindingView) -> String {
    match finding.added_ms {
        Some(added) if added >= 1.0 && comes_and_goes(finding) => trf!(
            "يتأخر {} من الردود بنحو {}.",
            "{} of replies are delayed by about {}.",
            percent(finding.share_pct),
            ms(added)
        ),
        Some(added) if added >= 1.0 => trf!(
            "الرد أبطأ من المعتاد بنحو {}.",
            "Replies are about {} slower than usual.",
            ms(added)
        ),
        _ => tr!("الرد أبطأ من المعتاد.", "Replies are slower than usual.").to_owned(),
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
    let name = |id: TargetId| {
        isolate(target(id).map_or(
            tr!("جهاز على الطريق", "A device along the route"),
            |t| &t.name,
        ))
    };
    match note {
        Note::IgnoresPing { target } => {
            let consequence = match fault {
                None => tr!(
                    " وما بعده سليم، فهذا ليس عطلًا.",
                    ", but everything beyond it is fine, so this isn't a fault."
                ),
                Some(f) if f.segments.len() > 1 => tr!(
                    "، فلا يمكن تحديد المكان أدق من ذلك.",
                    ", so the location can't be narrowed down further."
                ),
                Some(_) => tr!("، وهذا وحده ليس عطلًا.", ", which isn't a fault on its own."),
            };
            trf!(
                "{} لا يرد على ping{consequence}",
                "{} doesn't answer pings{consequence}",
                name(*target)
            )
        }
        Note::NeglectsPing { target: id } => {
            let excuse = match target(*id).map(|t| t.role) {
                Some(Role::Game) => tr!(
                    "، لكن حزمه تصل بانتظام",
                    ", but its packets arrive steadily"
                ),
                _ => tr!(" وما بعده سليم", ", but everything beyond it is fine"),
            };
            trf!(
                "{} يتأخر في الرد على ping أو يتجاهل بعض الطلبات{excuse}، فهذا ليس عطلًا.",
                "{} answers pings late or ignores some{excuse}, so this isn't a fault.",
                name(*id)
            )
        }
        Note::DestinationOnly { target } => {
            trf!(
                "المشكلة عند {} وحده، وباقي الإنترنت سليم.",
                "Only {} has a problem, and the rest of the internet is fine.",
                name(*target)
            )
        }
        Note::TooFewToJudge { lost } => {
            trf!(
                "ضاعت {} فقط، وهذا لا يكفي للحكم.",
                "Only {} lost, which isn't enough to judge.",
                packets(*lost)
            )
        }
    }
}

fn packets(count: u32) -> String {
    match count {
        1 => tr!("حزمة واحدة", "1 packet").to_owned(),
        2 => tr!("حزمتان", "2 packets").to_owned(),
        3..=10 => trf!("{count} حزم", "{count} packets"),
        _ => trf!("{count} حزمة", "{count} packets"),
    }
}

// ---- the path ---------------------------------------------------------------------------------

pub fn link_fine() -> &'static str {
    tr!("سليم", "Fine")
}
pub fn was_here() -> &'static str {
    tr!("كان العطل هنا", "The fault was here")
}
pub fn may_have_been_here() -> &'static str {
    tr!("ربما كان هنا", "Possibly here")
}
pub fn behind() -> &'static str {
    tr!("خلف العطل", "Beyond the fault")
}
pub fn ignores_ping() -> &'static str {
    tr!("لا يرد على ping", "Doesn't answer pings")
}
pub fn stand_in() -> &'static str {
    tr!(
        "الزمن لأقرب جهاز قبله",
        "Latency to the nearest device before it"
    )
}
pub fn names_trouble(slow: bool) -> &'static str {
    match slow {
        true => tr!("الـDNS بطيء", "DNS is slow"),
        false => tr!("الـDNS لا يرد", "DNS isn't responding"),
    }
}

/// Why nothing is known about the way to the game server.
pub fn not_measured(listening: Listening) -> &'static str {
    match listening {
        Listening::Off => tr!("لا يُقاس الآن", "Not measured now"),
        Listening::Unsupported
        | Listening::Missing
        | Listening::Outdated
        | Listening::Fails { .. } => tr!("لا يُقاس", "Not measured"),
        // The game runs, but it exchanges no packets with a server.
        Listening::Works => tr!("لا مباراة الآن", "No match now"),
    }
}

/// What is wrong with a link, in a word or two.
pub fn damage(finding: &FindingView, certain: bool) -> &'static str {
    match finding.kind {
        _ if !certain => tr!("ربما هنا", "Possibly here"),
        FaultKind::Outage if finding.restless => tr!("يتقطع", "Dropping"),
        FaultKind::Outage => tr!("مقطوع", "Down"),
        FaultKind::Delay if finding.own_traffic().is_some() => tr!("مزدحم", "Congested"),
        FaultKind::Delay if comes_and_goes(finding) => tr!("بطيء أحيانًا", "Slow at times"),
        FaultKind::Delay => tr!("بطيء", "Slow"),
        FaultKind::Stall => tr!("تتوقف حزمه", "Packets stalling"),
        FaultKind::Loss | FaultKind::LargeLoss | FaultKind::Dns => tr!("تضيع حزم", "Packets lost"),
    }
}

/// What is wrong between the PC and the router when Windows itself reports it.
pub fn unlinked(state: LinkState) -> &'static str {
    match state {
        LinkState::NoGateway => tr!("بلا عنوان", "No address"),
        _ => tr!("مفصول", "Unplugged"),
    }
}

/// Why nothing is said about the line.
pub fn unjudged(state: State) -> &'static str {
    match state {
        State::PingBlocked => tr!("محجوب", "Blocked"),
        State::SignIn => tr!("ينتظر الدخول", "Sign-in needed"),
        State::Waking => tr!("لا بيانات", "No data"),
        _ => tr!("نقيس الآن", "Measuring now"),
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

pub fn noted() -> &'static str {
    tr!("سُجّلت اللحظة", "Moment saved")
}
pub fn this_pc() -> &'static str {
    tr!("جهازك", "Your PC")
}
pub fn blocked() -> &'static str {
    tr!("القياس محجوب", "Monitoring is blocked")
}
pub fn sign_in() -> &'static str {
    tr!("سجّل الدخول", "Sign in")
}
pub fn unclear() -> &'static str {
    tr!("غير مؤكد", "Uncertain")
}
pub fn just_over() -> &'static str {
    tr!("زالت للتو", "Just cleared")
}

/// A place in as few words as possible.
pub fn word(segment: Segment) -> &'static str {
    match segment {
        Segment::PcRouter => tr!("الراوتر", "Router"),
        Segment::RouterProvider => match line::current() {
            Line::Unknown => tr!("الخط", "Line"),
            Line::Fiber => tr!("الألياف", "Fiber"),
            Line::Dsl => tr!("خط الهاتف", "Phone line"),
            Line::Coax => tr!("خط الكيبل", "Cable line"),
            Line::Mobile => tr!("شبكة الجوال", "Mobile"),
            Line::Satellite => tr!("القمر", "Satellite"),
            Line::Radio => tr!("اللاسلكي", "Radio link"),
            Line::Cable => tr!("الكبل", "Cable"),
        },
        Segment::RouterMiddle => tr!("قبل الوسيط", "Before middle router"),
        Segment::MiddleProvider => tr!("بعد الوسيط", "After middle router"),
        Segment::Provider => tr!("المزوّد", "Provider"),
        Segment::Game => tr!("الخادم", "Server"),
        Segment::Dns => tr!("الـDNS", "DNS"),
    }
}

pub fn perhaps(segment: Segment) -> String {
    trf!("ربما {}", "{}?", word(segment))
}

pub fn extent_in_short(finding: &FindingView, at: i64) -> Option<String> {
    Some(match finding.kind {
        FaultKind::Dns if finding.added_ms.is_some() => tr!("بطيء", "slow").to_owned(),
        FaultKind::Dns => tr!("لا يرد", "no response").to_owned(),
        FaultKind::Outage if finding.restless => tr!("يتقطع", "dropping").to_owned(),
        FaultKind::Outage => match (at - finding.since).max(0) / 1000 {
            seconds @ ..90 => trf!("مقطوع منذ {seconds} ث", "down for {seconds} s"),
            seconds => trf!("مقطوع منذ {} د", "down for {} min", seconds / 60),
        },
        FaultKind::Delay => {
            let Quantity { amount, unit } = extent(finding)?;
            // The sign would otherwise change sides.
            format!("\u{2066}{amount} {unit}\u{2069}")
        }
        FaultKind::Stall => trf!("توقف {}", "stalled {}", ms(path::size(finding)?)),
        FaultKind::Loss | FaultKind::LargeLoss => {
            trf!("ضياع {}", "loss {}", percent(path::size(finding)?))
        }
    })
}

/// A program on this PC fills the line.
pub fn own_use(usage: &Usage) -> String {
    let (what, _) = direction(usage.down_kbps, usage.up_kbps);
    trf!("{what} على جهازك", "{what} on your PC")
}

/// With a capital letter, where the language has them.
pub fn begin(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

/// What is wrong with a PC that is too busy.
pub fn strain(load: &Load) -> String {
    if load.stood_still() {
        return tr!("تجمّد لحظة", "froze for a moment").to_owned();
    }
    trf!("المعالج {}", "CPU {}", percent(load.cpu_pct.round()))
}

/// The reason for a moment of lag.
pub fn suspect(verdict: &Explanation) -> String {
    let suspect = match (&verdict.cause, verdict.level) {
        (Cause::Nothing, _) => return tr!("القياسات سليمة", "Measurements look normal").to_owned(),
        (Cause::Unknown, _) => return tr!("القياسات لا تكفي", "Not enough data").to_owned(),
        (Cause::Line { segments, .. }, level) => match (&segments[..], level) {
            ([place], Level::Medium | Level::High) => word(*place).to_owned(),
            ([place], _) => return perhaps(*place),
            _ => return tr!("السبب غير مؤكد", "Cause uncertain").to_owned(),
        },
        (Cause::OwnTraffic, _) => match &verdict.facts.usage {
            Some(usage) => own_use(usage),
            None => this_pc().to_owned(),
        },
        (Cause::Pc, _) => this_pc().to_owned(),
    };
    trf!("الأرجح: {suspect}", "Most likely: {suspect}")
}

// ---- the simulation ---------------------------------------------------------------------------

pub fn scenario(scenario: Scenario) -> &'static str {
    let cable = line::current() == Line::Cable;
    match scenario {
        Scenario::CableWeak if !cable => tr!("خط ضعيف", "Weak line"),
        Scenario::CableFlaps if !cable => tr!("خط يتقطع", "Dropping line"),
        Scenario::CableCut if !cable => tr!("خط مقطوع", "Line down"),
        Scenario::Fine => tr!("الإنترنت سليم", "Healthy internet"),
        Scenario::RouterLoss => tr!("ضعف قبل الراوتر", "Weak link before the router"),
        Scenario::CableWeak => tr!("كبل ضعيف", "Weak cable"),
        Scenario::UploadLoss => tr!("ضياع في الرفع", "Upload packet loss"),
        Scenario::CableBusy => tr!("ضغط على الخط", "Congested line"),
        Scenario::OwnDownload => tr!("تنزيل من جهازك", "Download on your PC"),
        Scenario::CableFlaps => tr!("كبل مرتخٍ", "Loose cable"),
        Scenario::CableCut => tr!("كبل مقطوع", "Cut cable"),
        Scenario::ProviderSlow => tr!("بطء عند المزوّد", "Slow provider"),
        Scenario::ProviderCut => tr!("انقطاع عند المزوّد", "Provider outage"),
        Scenario::GameSlow => tr!("بطء خادم اللعبة", "Slow game server"),
        Scenario::ServerStalls => tr!("توقف خادم اللعبة", "Game server stalls"),
        Scenario::BusyPc => tr!("معالج ممتلئ", "CPU overloaded"),
        Scenario::Unplugged => tr!("كبل الجهاز مفصول", "PC unplugged"),
        Scenario::NamesFail => tr!("تعطّل الـDNS", "DNS failure"),
        Scenario::NamesSlow => tr!("بطء الـDNS", "Slow DNS"),
        Scenario::PingsBlocked => tr!("طلبات ping محجوبة", "Pings blocked"),
        Scenario::SignIn => tr!("صفحة تسجيل دخول", "Sign-in page"),
        Scenario::SilentDevice => tr!("جهاز لا يرد على ping", "Device ignores pings"),
        Scenario::UnclearPlace => tr!("عطل ومكانه غير واضح", "Fault with an unclear location"),
        Scenario::WeakEvidence => tr!("دليل ضعيف", "Weak evidence"),
        Scenario::Sleep => tr!("سكون الجهاز", "PC asleep"),
        Scenario::FirstRun => tr!("أول تشغيل", "First launch"),
    }
}

/// What the pretend network does, so that it can be compared with what the app makes of it.
pub fn pretends(scenario: Scenario) -> String {
    let lost = percent(40.0);
    match scenario {
        Scenario::Fine => tr!("كل الوصلات سليمة.", "Every link is healthy."),
        Scenario::RouterLoss => {
            return trf!("يضيع نحو {lost} من الحزم بين جهازك والراوتر.", "About {lost} of packets are lost between your PC and the router.");
        }
        Scenario::CableWeak => {
            return trf!("يضيع نحو {lost} من الحزم بين الراوتر وجهاز المزوّد.", "About {lost} of packets are lost between the router and the provider gateway.");
        }
        Scenario::UploadLoss => {
            let lost = percent(30.0);
            return trf!("يضيع نحو {lost} مما يرسله جهازك بعد الراوتر، ويصل كل ما يُرسَل إليه.", "About {lost} of what your PC sends is lost beyond the router, while everything sent to it arrives.");
        }
        Scenario::CableBusy => {
            let late = ms(90.0);
            return trf!(
                "يتأخر كل رد نحو {late} بعد الراوتر، كأن جهازًا آخر في البيت ينزّل ملفات.", "Every reply is delayed by about {late} beyond the router, as if another device at home were downloading."
            );
        }
        Scenario::OwnDownload => {
            return trf!(
                "يتأخر كل رد نحو {} بعد الراوتر، بينما ينزّل {} ملفات على جهازك.", "Every reply is delayed by about {} beyond the router, while {} downloads files on your PC.",
                ms(90.0),
                isolate("steam.exe")
            );
        }
        Scenario::CableFlaps => tr!("ينقطع الخط بين الراوتر وجهاز المزوّد نحو 3 ثوانٍ، كل 9 ثوانٍ.", "The line between the router and the provider gateway drops for about 3 seconds, every 9 seconds."),
        Scenario::CableCut => tr!("لا يمر شيء بين الراوتر وجهاز المزوّد.", "Nothing gets through between the router and the provider gateway."),
        Scenario::ProviderSlow => {
            return trf!("يتأخر كل رد نحو {} بعد جهاز المزوّد.", "Every reply is delayed by about {} beyond the provider gateway.", ms(120.0));
        }
        Scenario::ProviderCut => tr!("لا يمر شيء بعد جهاز المزوّد.", "Nothing gets through beyond the provider gateway."),
        Scenario::GameSlow => {
            return trf!("يتأخر خادم اللعبة وحده نحو {}.", "Only the game server is delayed, by about {}.", ms(110.0));
        }
        Scenario::ServerStalls => tr!("تتوقف حزم خادم اللعبة نصف ثانية كل ثانيتين، وباقي الإنترنت سليم.", "The game server's packets stall for half a second every two seconds, while the rest of the internet is fine."),
        Scenario::BusyPc => tr!("الشبكة سليمة، لكن المعالج ممتلئ ولا يترك وقتًا للعبة.", "The network is fine, but the CPU is maxed out and leaves no time for the game."),
        Scenario::Unplugged => tr!("كبل الشبكة مفصول من جهازك.", "The network cable is unplugged from your PC."),
        Scenario::NamesFail => tr!("الخط سليم، لكن خادم الأسماء لا يرد.", "The line is fine, but the DNS server isn't responding."),
        Scenario::NamesSlow => tr!("خادم أسماء المواقع الأول لا يرد، فيُسأل الثاني بعد ثانية.", "The first DNS server doesn't respond, so the second one is asked after a second."),
        Scenario::PingsBlocked => tr!("طلبات ping محجوبة، وكل ما عداها يعمل.", "Pings are blocked, but everything else works."),
        Scenario::SignIn => tr!("لا تمر أي صفحة قبل تسجيل الدخول، كما في الفنادق.", "Nothing gets through before you sign in, as in hotels."),
        Scenario::SilentDevice => tr!("جهاز المزوّد يمرّر الحزم ولا يرد على ping.", "The provider gateway forwards packets but doesn't answer pings."),
        Scenario::UnclearPlace => {
            return trf!("يضيع نحو {lost} من الحزم بعد الراوتر، وجهاز المزوّد لا يرد على ping.", "About {lost} of packets are lost beyond the router, and the provider gateway doesn't answer pings.");
        }
        Scenario::WeakEvidence => tr!("تضيع حزمة من كل 14 بعد جهاز المزوّد، وهذا قليل على حكم سريع.", "One packet in 14 is lost beyond the provider gateway, which is too little for a quick verdict."),
        Scenario::Sleep => tr!("الجهاز نائم لثوانٍ. الفترة تُسجَّل بلا بيانات، لا انقطاعًا.", "The PC sleeps for a few seconds. This is recorded as missing data, not as an outage."),
        Scenario::FirstRun => tr!("البرنامج يعمل لأول مرة ولا يعرف المسار بعد.", "The app is launched for the first time and doesn't know the route yet."),
    }
    .to_owned()
}

/// One line for the list of events, and how sure it is.
pub fn incident(incident: &Incident) -> (String, Level) {
    let own = incident.usage.as_ref().filter(|_| incident.is_homemade());
    match own {
        Some(usage) => (
            trf!(
                "بطء بنحو {}، والسبب {}",
                "About {} slower, because of {}",
                ms(incident.added_ms),
                flow(usage)
            ),
            incident.level.min(Level::Medium),
        ),
        None => (fault(incident), incident.level),
    }
}

fn fault(incident: &Incident) -> String {
    let what = match incident.kind {
        FaultKind::Outage => tr!("انقطاع", "Outage").to_owned(),
        FaultKind::Loss => trf!(
            "فقد حزم بنحو {}",
            "About {} packet loss",
            percent(incident.loss_pct)
        ),
        FaultKind::LargeLoss => trf!(
            "فقد حزم كبيرة بنحو {}",
            "About {} loss of large packets",
            percent(incident.loss_pct)
        ),
        FaultKind::Delay => trf!("بطء بنحو {}", "About {} slower", ms(incident.added_ms)),
        FaultKind::Stall => match incident.stall_ms {
            Some(stall) => trf!(
                "توقف الحزم حتى {}",
                "Packets stalled for up to {}",
                ms(f64::from(stall))
            ),
            None => tr!("توقف الحزم للحظات", "Packets stalled briefly").to_owned(),
        },
        FaultKind::Dns if incident.is_slow_dns() => {
            return trf!(
                "تأخّر الـDNS، ويرد بعد نحو {}",
                "Slow DNS, about {} per lookup",
                ms(incident.added_ms)
            )
        }
        FaultKind::Dns => {
            return tr!("أسماء المواقع لا تُفتح (DNS)", "DNS lookups failed").to_owned()
        }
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
        ([place], Level::Medium | Level::High) => trf!("{what}، {}", "{what}, {}", blame(*place)),
        (all, _) => trf!(
            "{what}، والمكان غير مؤكد. الأقرب {}",
            "{what}, location uncertain. Most likely {}",
            places(all)
        ),
    }
}

/// What the list of events tells about a fault when it is opened: what else was measured, what that
/// looks like, and what to do about it.
fn known(incident: &Incident) -> Vec<String> {
    let mut details = Vec::new();
    let slower = incident.added_ms;
    if incident.is_slow_dns() {
        details.push(
            tr!(
                "كان الخط نفسه سليمًا، لكن المواقع كانت تتأخر قبل أن تبدأ بالفتح.",
                "The line itself was fine, but websites took a while to start loading."
            )
            .to_owned(),
        );
    } else if incident.kind == FaultKind::Dns {
        details.push(
            tr!(
                "كان الخط نفسه سليمًا، لكن خادم أسماء المواقع لم يرد.",
                "The line itself was fine, but the DNS server didn't respond."
            )
            .to_owned(),
        );
    } else if slower >= 1.0 && incident.kind != FaultKind::Delay {
        details.push(trf!(
            "وما وصل من الردود تأخّر نحو {}.",
            "The replies that did arrive were about {} slower.",
            ms(slower)
        ));
    } else if incident.loss_pct >= 0.1 && incident.kind == FaultKind::Delay {
        details.push(trf!(
            "وضاع معه نحو {} من الحزم.",
            "About {} of packets were lost as well.",
            percent(incident.loss_pct)
        ));
    }
    if let Some(stall) = incident
        .stall_ms
        .filter(|_| incident.kind != FaultKind::Stall)
    {
        details.push(trf!(
            "انتظرت اللعبة حزمة من الخادم حتى {}.",
            "The game waited up to {} for a packet from the server.",
            ms(f64::from(stall))
        ));
    }
    if incident.level == Level::Low {
        details.push(
            tr!(
                "الدليل أضعف من أن نؤكد المكان.",
                "The evidence is too weak to be sure of the location."
            )
            .to_owned(),
        );
    }
    details.extend(aftermath(incident));
    let advice = advise(&Source::of_incident(incident));
    if let Some(step) = advice.steps.first() {
        details.push(trf!("ابدأ بهذا: {}.", "Try this first: {}.", step.text));
    }
    details
}

/// What else is known about a fault that is over.
pub fn aftermath(incident: &Incident) -> Vec<String> {
    use Segment::{Game, MiddleProvider, PcRouter, Provider, RouterProvider};
    let mut details: Vec<String> = incident.direction.map(one_way).into_iter().collect();
    if let Some(usage) = incident.usage.as_ref() {
        match usage.part {
            Part::Cause => {}
            Part::Unclear => details.push(trf!(
                "كان هناك {}، ولا يظهر إن كان هو السبب.", "There was {}, but it's unclear whether that was the cause.",
                flow(usage)
            )),
            Part::None => details.push(
                tr!("لم يكن جهازك يستخدم الإنترنت تقريبًا، فقد يكون السبب جهازًا آخر في البيت.", "Your PC was barely using the internet, so another device at home may be the cause.").to_owned(),
            ),
        }
        details.push(others().to_owned());
        return details;
    }
    if incident.level == Level::Low {
        return details;
    }
    let hint = match (incident.hint, &incident.segments[..]) {
        (Some(Hint::Wifi), _) => tr!(
            "كان جهازك على الواي فاي، وقد تكون الإشارة هي السبب.",
            "Your PC was on Wi-Fi, and the signal may be the cause."
        ),
        (Some(Hint::Cut), [PcRouter]) => tr!(
            "الأقرب أن كبل جهازك انفصل، أو أن الراوتر انطفأ.",
            "Most likely your PC's cable was unplugged or the router was off."
        ),
        (Some(Hint::Cut), [RouterProvider | MiddleProvider]) => {
            tr!("قد يكون الكبل انفصل، أو انطفأ الراوتر الوسيط أو جهاز المزوّد.", "The cable may have been unplugged, or the middle router or the provider gateway may have been off.")
        }
        (Some(Hint::WeakLink), segments) if !matches!(segments, [Provider | Game]) => {
            tr!("ضاعت الحزم دون أن يزيد زمن الاستجابة، وهذا يشبه كبلًا أو طرف كبل ضعيفًا.", "Packets were lost without higher latency. This looks like a weak cable or connector.")
        }
        (Some(Hint::Congestion), [Provider]) => {
            tr!("زاد زمن الاستجابة، وهذا يشبه ازدحامًا عند المزوّد أو تنزيلًا كبيرًا في البيت.", "Latency went up. This looks like congestion at the provider or a large download at home.")
        }
        (Some(Hint::Congestion), segments) if segments != [Game] => {
            tr!("زاد زمن الاستجابة، وهذا يشبه ضغطًا على الخط من تنزيل أو من أجهزة أخرى في البيت.", "Latency went up. This looks like congestion from a download or other devices at home.")
        }
        _ => return details,
    };
    let own = match &incident.segments[..] {
        [RouterProvider | MiddleProvider] => of_line(incident.hint, false),
        _ => None,
    };
    details.push(own.unwrap_or(hint).to_owned());
    details
}

pub fn gap(reason: GapReason) -> &'static str {
    match reason {
        GapReason::AppClosed => tr!(
            "لا توجد بيانات: البرنامج أو الجهاز كان مغلقًا",
            "No data: the app or the PC was off"
        ),
        GapReason::Sleep => tr!(
            "لا توجد بيانات: الجهاز كان في وضع السكون",
            "No data: the PC was asleep"
        ),
        GapReason::Paused => tr!(
            "لا توجد بيانات: الجهاز كان متوقفًا",
            "No data: the PC was suspended"
        ),
        GapReason::ClockChange => tr!(
            "لا توجد بيانات: تغيّر وقت الجهاز",
            "No data: the PC's clock was changed"
        ),
    }
}

// ---- the timeline -----------------------------------------------------------------------------

pub fn not_yet() -> &'static str {
    tr!(
        "لم يكن البرنامج قد بدأ التسجيل",
        "Recording hadn't started yet"
    )
}
pub fn no_data() -> &'static str {
    tr!("لا توجد بيانات", "No data")
}
pub fn blocked_then() -> &'static str {
    tr!(
        "كان القياس محجوبًا، وهذا ليس انقطاعًا",
        "Monitoring was blocked, which isn't an outage"
    )
}
pub fn was_fine() -> &'static str {
    tr!("كان الإنترنت سليمًا", "The internet was fine")
}
pub fn no_clear_fault() -> &'static str {
    tr!("لا عطل واضحًا في هذه اللحظة", "No clear fault at this moment")
}
pub fn not_counted() -> &'static str {
    tr!(
        "هذه الفترة لا تُحسب عطلًا.",
        "This period isn't counted as a fault."
    )
}

/// The name of a row.
pub fn lane(lane: Lane) -> &'static str {
    match lane {
        Lane::Pc => this_pc(),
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
        2 => trf!(
            "عطلان متقاربان. أطولهما: {longest}",
            "Two faults close together. The longest: {longest}"
        ),
        3..=10 => trf!(
            "{count} أعطال متقاربة. أطولها: {longest}",
            "{count} faults close together. The longest: {longest}"
        ),
        _ => trf!(
            "{count} عطلًا متقاربًا. أطولها: {longest}",
            "{count} faults close together. The longest: {longest}"
        ),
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
    median_ms.map_or(String::new(), |median| {
        trf!("زمن الاستجابة {}، و", "Latency {}. ", ms(median))
    })
}

pub fn none_lost(median_ms: Option<f64>) -> String {
    trf!(
        "{}لم تضع أي حزمة إلى الإنترنت.",
        "{}No packets to the internet were lost.",
        with_ping(median_ms)
    )
}

fn lost_to(Lost { name, sent, lost }: &Lost) -> String {
    trf!(
        "ضاعت {} من {sent} إلى {}",
        "Lost: {} of {sent} to {}",
        packets(*lost),
        isolate(name)
    )
}

pub fn a_few_lost(median_ms: Option<f64>, lost: &Lost) -> String {
    let begin = with_ping(median_ms);
    trf!(
        "{begin}{}، وهذا لا يكفي للحكم.",
        "{begin}{}, which isn't enough to judge.",
        lost_to(lost)
    )
}

/// The others answered as always.
pub fn one_server_lost(median_ms: Option<f64>, lost: &Lost) -> String {
    let begin = with_ping(median_ms);
    trf!(
        "{begin}{} وحده، فالسبب عنده لا في خطك.",
        "{begin}{} only, so the cause is there and not on your line.",
        lost_to(lost)
    )
}

/// What this PC did at that time.
pub fn pc_then(load: &Load) -> String {
    /// Below that, it does not matter which program it was.
    const NOTABLE_KBPS: f64 = 1_000.0;
    let heaviest = load.heaviest.as_ref();
    let heaviest = heaviest.filter(|s| s.amount >= NOTABLE_KBPS);
    let program = heaviest.map_or(String::new(), |share| {
        trf!(
            "، وأكثر من استخدم الإنترنت {}",
            ". {} used the internet most",
            isolate(&share.program)
        )
    });
    trf!(
        "المعالج {}، والتنزيل {}، والرفع {}{program}.",
        "CPU {}, download {}, upload {}{program}.",
        percent(load.cpu_pct.round()),
        rate(load.down_kbps),
        rate(load.up_kbps)
    )
}

// ---- moments of lag ---------------------------------------------------------------------------

/// The most likely reason for a moment at which the user felt lag, in one line.
pub fn moment(moment: &Moment) -> String {
    let Some(verdict) = &moment.verdict else {
        return tr!("لحظة تأخّر، ولم تُحلَّل بعد", "Lag, not analyzed yet").to_owned();
    };
    match &verdict.cause {
        Cause::Line { segments, .. } => match (&segments[..], verdict.level) {
            ([place], Level::Medium | Level::High) => {
                trf!(
                    "لحظة تأخّر، والمشكلة {}",
                    "Lag, and the problem was {}",
                    blame(*place)
                )
            }
            (all, _) => trf!(
                "لحظة تأخّر، والسبب غير مؤكد. الأقرب {}",
                "Lag, cause uncertain. Most likely {}",
                places(all)
            ),
        },
        Cause::OwnTraffic => {
            let usage = verdict.facts.usage.as_ref();
            let (what, _) = usage.map_or((tr!("تنزيل", "a download"), 0.0), |u| {
                direction(u.down_kbps, u.up_kbps)
            });
            trf!(
                "لحظة تأخّر، والأرجح أنها من {what} على جهازك",
                "Lag, most likely from {what} on your PC"
            )
        }
        Cause::Pc => tr!(
            "لحظة تأخّر، والأرجح أن السبب جهازك نفسه",
            "Lag, most likely caused by your PC itself"
        )
        .to_owned(),
        Cause::Nothing => tr!(
            "لحظة تأخّر، والقياسات كانت سليمة",
            "Lag, but measurements looked normal"
        )
        .to_owned(),
        Cause::Unknown => tr!("لحظة تأخّر بلا قياسات كافية", "Lag, without enough data").to_owned(),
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
        lines.push(trf!("كان هناك {}.", "There was {}.", flow(usage)));
    }
    lines.extend(facts.load.as_ref().and_then(processors));
    if verdict.cause == Cause::Nothing {
        lines.push(match facts.receive_gap_ms {
            Some(..SHORT_GAP_MS) => {
                tr!("فالأرجح أن السبب داخل الخادم أو في اللعبة نفسها، لا في خطك.", "So the cause is most likely the server or the game itself, not your line.")
            }
            Some(_) => tr!("وهذا أقصر من أن نحكم على سببه.", "This is too short to tell the cause."),
            None => tr!("قد يكون السبب من خادم اللعبة أو من اللعبة نفسها. والانقطاع الأقصر من ربع ثانية قد يقع بين طلبين فلا يظهر.", "The cause may be the game server or the game itself. An outage shorter than a quarter of a second can fall between two pings and go unnoticed."),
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
        trf!(
            "توقفت اللعبة نفسها عن الإرسال نحو {}، كأنها تجمّدت.",
            "The game itself stopped sending for about {}, as if it had frozen.",
            long(send)
        )
    } else if receive >= SHORT_GAP_MS {
        trf!(
            "انتظرت اللعبة حزمة من الخادم حتى {}.",
            "The game waited up to {} for a packet from the server.",
            long(receive)
        )
    } else {
        tr!(
            "وصلت حزم الخادم وخرجت حزم اللعبة بانتظام.",
            "Packets flowed steadily in both directions."
        )
        .to_owned()
    })
}

fn pings(facts: &Facts) -> Option<String> {
    let (sent, lost) = (facts.sent, facts.lost);
    match (lost, facts.lost_in_row) {
        _ if sent == 0 => None,
        (0, _) => Some(tr!("لم يضع أي طلب.", "No pings were lost.").to_owned()),
        (1, _) => Some(tr!("ضاع طلب واحد فقط.", "Only one ping was lost.").to_owned()),
        (_, 0 | 1) => Some(trf!(
            "ضاع {lost} من {sent} طلبًا، متفرقة.",
            "{lost} of {sent} pings were lost, none back to back."
        )),
        (_, row) if row == lost => Some(trf!(
            "ضاع {lost} من {sent} طلبًا، متتالية.",
            "{lost} of {sent} pings were lost, in a row."
        )),
        (_, row) => Some(trf!(
            "ضاع {lost} من {sent} طلبًا، وأطول انقطاع {row} متتالية.",
            "{lost} of {sent} pings were lost, up to {row} in a row."
        )),
    }
}

fn reply_times(facts: &Facts) -> Option<String> {
    let (usual, worst) = (facts.usual_ms?, facts.worst_ms?);
    Some(match worst - usual {
        ..20.0 => trf!(
            "بقي زمن الاستجابة قريبًا من المعتاد، {}.",
            "Latency stayed close to the usual {}.",
            ms(usual)
        ),
        _ => trf!(
            "وصل زمن الاستجابة إلى {}، والمعتاد {}.",
            "Latency reached {}, compared with the usual {}.",
            ms(worst),
            ms(usual)
        ),
    })
}

fn processors(load: &Load) -> Option<String> {
    let culprit = load.culprit().map_or(String::new(), |name| {
        trf!(
            "، وأكثر ما يشغله غير اللعبة {}",
            ", mostly because of {}, not counting the game",
            isolate(name)
        )
    });
    if load.stood_still() {
        let stood = ms(f64::from(load.late_ms));
        return Some(trf!(
            "تجمّد الجهاز نفسه نحو {stood}{culprit}.",
            "The PC itself froze for about {stood}{culprit}."
        ));
    }
    let busy = percent(load.cpu_pct.round());
    (load.cpu_pct >= 90.0).then(|| {
        trf!(
            "كان المعالج مشغولًا بنسبة {busy}{culprit}.",
            "The CPU was at {busy}{culprit}."
        )
    })
}

// ---- after a match ----------------------------------------------------------------------------

/// What a felt moment was, where it is clear that it is about one.
pub fn felt(verdict: Option<&Explanation>) -> String {
    let Some(verdict) = verdict else {
        return tr!("لم تُحلَّل بعد", "Not analyzed yet").to_owned();
    };
    let facts = &verdict.facts;
    match &verdict.cause {
        Cause::Line { kind, segments, .. } => {
            let peak = facts.worst_ms.zip(facts.usual_ms);
            let peak = peak.filter(|(worst, usual)| worst - usual >= 20.0);
            let what = match (facts.receive_gap_ms, facts.lost_in_row, peak, kind) {
                (Some(gap), ..) if gap >= FELT_MS => {
                    trf!(
                        "توقف الحزم حتى {}",
                        "Packets stalled for up to {}",
                        ms(f64::from(gap))
                    )
                }
                (_, 2, ..) => tr!("ضياع حزمتين متتاليتين", "2 packets lost in a row").to_owned(),
                (_, 3.., ..) => trf!(
                    "ضياع {} متتالية",
                    "{} lost in a row",
                    packets(facts.lost_in_row)
                ),
                (_, _, Some((worst, _)), _) => {
                    trf!("زمن استجابة وصل إلى {}", "Latency reached {}", ms(worst))
                }
                (.., FaultKind::Delay) => tr!("بطء للحظة", "Briefly slow").to_owned(),
                (.., FaultKind::Stall) => {
                    tr!("توقف الحزم للحظة", "Packets stalled briefly").to_owned()
                }
                _ => tr!("ضياع حزم للحظة", "Brief packet loss").to_owned(),
            };
            with_place(&what, segments, verdict.level)
        }
        Cause::OwnTraffic => {
            let use_of_line = facts.usage.as_ref().map_or(
                tr!("تنزيل على جهازك", "a download on your PC").to_owned(),
                own_use,
            );
            trf!(
                "الخط مزدحم، والأرجح أن السبب {use_of_line}",
                "The line was congested, most likely by {use_of_line}"
            )
        }
        Cause::Pc => tr!(
            "الأرجح أن السبب جهازك نفسه",
            "Most likely caused by your PC itself"
        )
        .to_owned(),
        Cause::Nothing => tr!("القياسات كانت سليمة", "Measurements looked normal").to_owned(),
        Cause::Unknown => tr!("لا قياسات كافية", "Not enough data").to_owned(),
    }
}

/// The one sentence about a match. `name` gives a device the name that the user knows it by.
pub fn conclusion(total: u32, outcome: &Outcome, name: impl Fn(Role) -> String) -> String {
    let lags = match total {
        1 => tr!("لحظة تأخّر واحدة", "1 lag moment").to_owned(),
        2 => tr!("لحظتا تأخّر", "2 lag moments").to_owned(),
        _ => format!(
            "{total} {}",
            counted(
                total,
                tr!("لحظات تأخّر", "lag moments"),
                tr!("لحظة تأخّر", "lag moment")
            )
        ),
    };
    match outcome {
        Outcome::Quiet => tr!("لا لحظات تأخّر", "No lag moments").to_owned(),
        Outcome::Unexplained { measured: true } => {
            let there = match total {
                1 => tr!("فيها", "for it"),
                2 => tr!("فيهما", "for both"),
                _ => tr!("فيها كلها", "for all of them"),
            };
            trf!(
                "{lags}، والقياسات كانت سليمة {there}",
                "{lags}, but measurements looked normal {there}"
            )
        }
        Outcome::Unexplained { measured: false } => trf!(
            "{lags}، ولا قياسات كافية لمعرفة السبب",
            "{lags}, without enough data to tell why"
        ),
        Outcome::Single(culprits, Level::Low) => {
            let maybe: Vec<String> = culprits.iter().map(|c| origin(*c, &name)).collect();
            trf!(
                "{lags}، ومكانها غير مؤكد. الأقرب {}",
                "{lags}, location uncertain. Most likely {}",
                maybe.join(tr!("، أو ", ", or "))
            )
        }
        Outcome::Single(culprits, _) => {
            let known: Vec<String> = culprits.iter().map(|c| origin(*c, &name)).collect();
            trf!(
                "{lags}، {}",
                "{lags}, {}",
                known.join(tr!("، أو ", ", or "))
            )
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
            let of_them = if total == 2 {
                tr!("منهما", "of them")
            } else {
                tr!("منها", "of them")
            };
            let most = match (level, all, total) {
                (Level::Low, true, 2) => trf!(
                    "{lags}، والأقرب أنهما {origin}",
                    "{lags}, most likely both {origin}"
                ),
                (Level::Low, true, _) => trf!(
                    "{lags}، والأقرب أنها كلها {origin}",
                    "{lags}, most likely all {origin}"
                ),
                (Level::Low, false, _) => {
                    let some = so_many(*count, false);
                    trf!(
                        "{lags}، والأقرب أن {some} {of_them} {origin}",
                        "{lags}, most likely {some} {of_them} {origin}"
                    )
                }
                (_, true, 2) => trf!("{lags}، كلتاهما {origin}", "{lags}, both {origin}"),
                (_, true, _) => trf!("{lags}، كلها {origin}", "{lags}, all {origin}"),
                (_, false, _) => trf!(
                    "{lags}، {} {of_them} {origin}",
                    "{lags}, {} {of_them} {origin}",
                    so_many(*count, true)
                ),
            };
            match others[..] {
                [(None, rest)] => trf!(
                    "{most}، و{} {}",
                    "{most}, and {} {}",
                    so_many(rest, true),
                    no_reason()
                ),
                _ => most,
            }
        }
        Outcome::Various(_) => trf!("{lags} من أماكن مختلفة", "{lags} in different places"),
        Outcome::Unclear if total == 2 => trf!(
            "{lags}، ومكانهما غير مؤكد",
            "{lags}, but the location is uncertain"
        ),
        Outcome::Unclear => trf!(
            "{lags}، ومكانها غير مؤكد",
            "{lags}, but the location is uncertain"
        ),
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
            details.push(
                tr!(
                    "لم يظهر أي عطل في القياسات، ولم تضغط المفتاح.",
                    "No faults were measured, and you didn't press the key."
                )
                .to_owned(),
            );
        }
        Outcome::Unexplained { measured: true } => details.push(
            tr!(
                "قد يكون السبب من اللعبة نفسها أو من خادمها، أو انقطاعًا أقصر من أن يُقاس.",
                "The cause may be the game itself, its server, or an outage too short to measure."
            )
            .to_owned(),
        ),
        Outcome::Single(culprits, _) if culprits[..] == [CABLE] => {
            details.extend(cable_or_middle().map(str::to_owned));
        }
        Outcome::Mostly {
            culprit,
            level,
            weak,
            others,
            ..
        } => {
            let cable = cable_or_middle().filter(|_| *culprit == CABLE);
            details.extend(cable.map(str::to_owned));
            if *weak && *level > Level::Low {
                details.push(tr!("قد لا تكفي لحظة وحدها، لكن تكرار المكان نفسه يرجّح السبب.", "One moment alone may not be enough, but the same location repeatedly points to the cause.").to_owned());
            }
            if others.iter().any(|(culprit, _)| culprit.is_some()) {
                details.push(trf!(
                    "والباقي: {}.",
                    "The rest: {}.",
                    origins(others, &name)
                ));
            }
        }
        Outcome::Various(all) => details.push(format!("{}.", origins(all, &name))),
        _ => {}
    }
    details.extend(direction.map(one_way));
    details
}

fn cable_or_middle() -> Option<&'static str> {
    (line::current() == Line::Cable).then_some(tr!(
        "أي من الكبل أو الراوتر الوسيط.",
        "Either the cable or the middle router."
    ))
}
fn no_reason() -> &'static str {
    tr!("بلا سبب ظاهر", "without a visible cause")
}

fn origins(origins: &Origins, name: &impl Fn(Role) -> String) -> String {
    let each = origins.iter().map(|(culprit, count)| {
        let origin = culprit.map_or(no_reason().to_owned(), |c| origin(c, name));
        format!("{} {origin}", so_many(*count, true))
    });
    each.collect::<Vec<_>>().join(tr!("، و", ", and "))
}

pub fn whole_session() -> &'static str {
    tr!("حُلّلت جلسة اللعب كلها مرة واحدة، لأن بداية المباراة ونهايتها لا تُعرفان بدون خدمة توقيت الحزم.", "Your whole session was reviewed at once, because the app can't tell when a match starts and ends without the packet timing service.")
}

/// The game server fell silent so many times while everything else was fine.
pub fn silent_server(times: u32) -> String {
    let times = format!(
        "{times} {}",
        counted(times, tr!("مرات", "times"), tr!("مرة", "time"))
    );
    trf!("سكت الخادم {times} للحظات وزمن الاستجابة سليم. قد يكون هذا طبعه، فلم يُحسب من التأخّر.", "The server briefly went silent {times} while latency was fine. That may be normal for it, so it isn't counted as lag.")
}

/// The processor was busy for this share of the time.
pub fn busy_pc(share: f64) -> String {
    let share = percent((share * 100.0).round());
    trf!("كان المعالج شبه ممتلئ في نحو {share} من الوقت، وهذا وحده قد يبطئ اللعبة.", "The CPU was nearly maxed out for about {share} of the time, which can slow the game down on its own.")
}

pub fn missing(ms: i64) -> String {
    let minutes = match (ms as f64 / 60_000.0).round() as u32 {
        0 | 1 => tr!("دقيقة", "a minute").to_owned(),
        2 => tr!("دقيقتين", "2 minutes").to_owned(),
        n => format!(
            "{n} {}",
            counted(n, tr!("دقائق", "minutes"), tr!("دقيقة", "minute"))
        ),
    };
    trf!(
        "لا توجد بيانات عن {minutes} من هذا الوقت.",
        "Data is missing for {minutes} of this period."
    )
}

/// Completes "so many of them are ...".
fn origin(culprit: Culprit, name: &impl Fn(Role) -> String) -> String {
    use Segment::{MiddleProvider, PcRouter, RouterMiddle, RouterProvider};
    let between =
        |a: String, b: Role| trf!("بين {a} و{}", "between {a} and {}", definite(&name(b)));
    let device = |role| definite(&name(role));
    match culprit {
        Culprit::Line(PcRouter) => between(tr!("جهازك", "your PC").to_owned(), Role::Router),
        Culprit::Line(RouterMiddle) => between(device(Role::Router), Role::Middle),
        Culprit::Line(MiddleProvider) => between(device(Role::Middle), Role::Provider),
        Culprit::Line(RouterProvider) => between(device(Role::Router), Role::Provider),
        Culprit::Line(place) => blame(place).to_owned(),
        Culprit::OwnTraffic => tr!(
            "بسبب تنزيل أو رفع على جهازك",
            "caused by a download or upload on your PC"
        )
        .to_owned(),
        Culprit::Pc => tr!("بسبب جهازك نفسه", "caused by your PC itself").to_owned(),
    }
}

/// The name of a device inside a sentence. In Arabic a Latin name gets the article, and in English
/// the names that the app itself has given do.
fn definite(name: &str) -> String {
    if current() == Language::English {
        let own = NAMED.into_iter().find(|r| role(*r) == name);
        return own.map_or(isolate(name), |_| format!("the {}", name.to_lowercase()));
    }
    match name.starts_with(|c: char| c.is_alphabetic() && !c.is_ascii()) {
        true => name.to_owned(),
        false => trf!("الـ{}", "{}", isolate(name)),
    }
}

/// So many moments of lag, which are feminine in Arabic.
fn so_many(count: u32, subject: bool) -> String {
    match (count, subject) {
        (1, _) => tr!("واحدة", "one").to_owned(),
        (2, true) => tr!("اثنتان", "2").to_owned(),
        (2, false) => tr!("اثنتين", "2").to_owned(),
        _ => count.to_string(),
    }
}

/// The form of a noun after a number of three and more. In English `many` is the form after one.
fn counted(count: u32, few: &'static str, many: &'static str) -> &'static str {
    if current() == Language::English {
        return if count == 1 { many } else { few };
    }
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
            details: known(&i),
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
        Level::Low => tr!("غير مؤكد", "Uncertain"),
        Level::Medium => tr!("ثقة متوسطة", "Medium confidence"),
        Level::High => tr!("ثقة عالية", "High confidence"),
    }
}

/// What a device is called as long as the user gives it no other name.
pub fn role(role: Role) -> &'static str {
    match role {
        Role::Router => tr!("الراوتر", "Router"),
        Role::Middle => tr!("الراوتر الوسيط", "Middle router"),
        Role::Provider => tr!("جهاز المزوّد", "Provider gateway"),
        Role::Internet => tr!("الإنترنت", "Internet"),
        Role::Game => tr!("خادم اللعبة", "Game server"),
        Role::Dns => "DNS",
    }
}

/// The devices that begin with such a name.
const NAMED: [Role; 5] = [
    Role::Router,
    Role::Middle,
    Role::Provider,
    Role::Internet,
    Role::Game,
];

/// A stored name in the language of now, if it was the app that gave it. The user can have changed
/// the language since.
pub fn rename(name: &mut String) {
    const OLD: [(&str, Role); 12] = [
        ("الراوتر", Role::Router),
        ("Router", Role::Router),
        ("الراوتر الوسيط", Role::Middle),
        ("Middle router", Role::Middle),
        ("جهاز المزوّد", Role::Provider),
        ("Provider gateway", Role::Provider),
        // Before version 0.9.1.
        ("Provider's device", Role::Provider),
        ("الإنترنت", Role::Internet),
        ("Internet", Role::Internet),
        ("خادم اللعبة", Role::Game),
        ("Game server", Role::Game),
        // Before version 0.6.
        ("سيرفر اللعبة", Role::Game),
    ];
    if let Some((_, given)) = OLD.iter().find(|(old, _)| old == name) {
        *name = role(*given).to_owned();
    }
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
    fn the_log_tells_more_about_a_fault_when_it_is_opened() {
        use Segment::{PcRouter, Provider, RouterProvider};
        let told = |fault: Fault, seconds: f64| {
            let mut world = World::new(7, targets(false, true));
            world.run(120.0);
            world.net.faults.push(fault);
            world.run(seconds);
            let [incident] = &world.incidents.values().collect::<Vec<_>>()[..] else {
                panic!("{:#?}", world.incidents);
            };
            let lines = known(incident);
            println!("{}\n  {}", super::incident(incident).0, lines.join("\n  "));
            lines.join(" ")
        };
        let weak = told(Fault::Loss(RouterProvider, 0.3), 60.0);
        assert!(weak.contains("كبلًا أو طرف كبل ضعيفًا") && weak.contains("ابدأ بهذا: "));
        let cut = told(Fault::Cut(PcRouter), 40.0);
        assert!(cut.contains("كبل جهازك انفصل"));
        assert!(told(Fault::Delay(Provider, 90.0), 60.0).contains("ازدحامًا"));
        assert!(told(Fault::DnsDown, 60.0).contains("لم يرد"));
        assert!(told(Fault::DnsSlow(1_500.0), 60.0).contains("تتأخر"));
    }

    /// Every sentence has to work in English too: this goes through all kinds of trouble.
    #[test]
    fn it_speaks_english_too() {
        use crate::language::within;
        within(Language::English, || {
            let arabic = |text: &str| text.chars().any(|c| ('\u{600}'..='\u{6ff}').contains(&c));
            for scenario in Scenario::ALL {
                assert!(!arabic(super::scenario(scenario)) && !arabic(&pretends(scenario)));
            }
            for (fault, title) in [
                (
                    Fault::Loss(Segment::PcRouter, 0.3),
                    "The problem is between your PC and the router",
                ),
                (
                    Fault::Cut(Segment::Provider),
                    "Your internet is down, and the problem is at the provider",
                ),
                (Fault::ServerDown(SERVER_A), "Excellent"),
            ] {
                let said = after(&[fault], 14.0);
                assert_eq!(said.title, title);
                assert!(!said.details.iter().any(|d| arabic(d)), "{said:#?}");
            }
            let name = |role| super::role(role).to_owned();
            let most = Outcome::Mostly {
                culprit: Culprit::Line(Segment::RouterProvider),
                count: 4,
                level: Level::High,
                weak: false,
                others: vec![(Some(Culprit::Line(Segment::Provider)), 1)],
            };
            assert_eq!(
                conclusion(5, &most, name),
                "5 lag moments, 4 of them between the router and the provider gateway"
            );
            assert_eq!(
                conclusion(1, &Outcome::Unclear, name),
                "1 lag moment, but the location is uncertain"
            );
            let mut given = "الراوتر الوسيط".to_owned();
            rename(&mut given);
            assert_eq!(given, "Middle router");
            let mut own = "راوتر الصالة".to_owned();
            rename(&mut own);
            assert_eq!(own, "راوتر الصالة");
        });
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
                "المشكلة من خادم اللعبة أو طريقه",
            ),
            (
                Fault::Cut(Segment::Provider),
                "الإنترنت مقطوع، والمشكلة من المزوّد",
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
        assert_eq!(said.details, ["الطريق سليم من جهازك إلى خادم اللعبة."]);

        let said = playing(&[Fault::ServerStalls(2_000, 500)], 30.0);
        assert_eq!(said.title, "المشكلة من خادم اللعبة أو طريقه");
        assert_eq!(
            said.details,
            ["تتوقف حزم الخادم للحظات، وأطولها \u{2066}528 ms\u{2069}، بينما يرد باقي الإنترنت بلا ضياع."]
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
        assert_eq!(said.title, "القياس محجوب، والإنترنت يعمل");
        assert!(
            said.details[1].starts_with("حزم خادم اللعبة تصل"),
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
            (Fault::Cut(Segment::Provider), "عاد الإنترنت للتو"),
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
            "الإنترنت يتقطع، والمشكلة من الكبل أو الراوتر الوسيط"
        );
        assert!(said.details[0].starts_with("ينقطع الإنترنت ثم يعود"));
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
        assert_eq!(said.title, "الإنترنت مقطوع، والمكان غير مؤكد");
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
        assert_eq!(said.details[2], others());

        let mut snapshot = world.engine.snapshot();
        let finding = snapshot.finding.as_mut().unwrap();
        assert_eq!(finding.level, Level::High);
        finding.usage = Some(usage(Part::Cause, false));
        let finding = finding.clone();
        let said = headline(&snapshot);
        assert_eq!(said.title, "الخط مزدحم، والسبب تنزيل على جهازك");
        assert_eq!(said.level, Some(Level::Medium), "that is only a good guess");
        let said = said.details;
        assert_eq!(
            said[1],
            format!(
                "بدأ هذا مع تنزيل على جهازك بنحو {}، غالبًا من {}.",
                isolate("42 Mbps"),
                isolate("steam.exe")
            )
        );
        assert_eq!(said[2], others());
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
        assert_eq!(said, "لحظة تأخّر، والقياسات كانت سليمة");
        assert_eq!(why[0], "لم يضع أي طلب.");
        assert!(why[1].starts_with("بقي زمن الاستجابة قريبًا"), "{why:#?}");
        assert!(why[2].contains("ربع ثانية"), "{why:#?}");

        world.run_with(Fault::Cut(Segment::Provider), 1.8);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة تأخّر، والمشكلة من المزوّد");
        assert!(why[0].contains("متتالية"), "{why:#?}");

        world.run_with(Fault::Delay(Segment::Game, 160.0), 5.0);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة تأخّر، والمشكلة من خادم اللعبة أو طريقه");
        assert!(why[1].starts_with("وصل زمن الاستجابة إلى"), "{why:#?}");

        world.load = Some(Load {
            cpu_pct: 99.0,
            ..Load::default()
        });
        world.run(20.0);
        let (said, why) = tell(&mut world);
        assert_eq!(said, "لحظة تأخّر، والأرجح أن السبب جهازك نفسه");
        assert!(why.last().unwrap().contains("المعالج مشغولًا"), "{why:#?}");
    }

    #[test]
    fn counted_words_follow_arabic_grammar() {
        assert_eq!(packets(1), "حزمة واحدة");
        assert_eq!(packets(2), "حزمتان");
        assert_eq!(packets(7), "7 حزم");
        assert_eq!(packets(12), "12 حزمة");
    }

    #[test]
    fn every_kind_of_line_is_called_by_its_name() {
        let faults = [
            Fault::Cut(Segment::RouterProvider),
            Fault::Loss(Segment::RouterProvider, 0.3),
        ];
        for language in [Language::Arabic, Language::English] {
            for fault in faults {
                let mut said = Vec::new();
                for kind in Line::ALL {
                    let headline = crate::language::within(language, || {
                        line::within(kind, || {
                            let mut world = World::new(5, targets(false, false));
                            world.run(60.0);
                            world.run_with(fault, 30.0);
                            headline(&world.engine.snapshot())
                        })
                    });
                    let whole = format!("{} {}", headline.title, headline.details.join(" "));
                    let old = ["الراوتر الوسيط", "middle router"];
                    let mentions = old.iter().any(|w| whole.contains(w));
                    assert_eq!(mentions, kind == Line::Cable, "{kind:?}: {whole}");
                    assert!(headline.details.len() >= 2, "{kind:?}: {whole}");
                    assert!(!said.contains(&whole), "{kind:?}: {whole}");
                    said.push(whole);
                }
            }
        }
    }

    #[test]
    fn what_a_line_always_does_is_explained() {
        let mut world = World::new(5, targets(false, false));
        world.net.faults = vec![Fault::Wavers(Segment::RouterProvider, 30.0, 14.0)];
        world.run(300.0);
        let said = |kind| line::within(kind, || headline(&world.engine.snapshot()));
        let mobile = said(Line::Mobile);
        assert_eq!(mobile.title, "ممتاز");
        assert!(mobile.details[1].contains("طبيعي"), "{mobile:?}");
        assert!(said(Line::Unknown).details[1].contains("لا يُحسب"));
    }

    #[test]
    fn without_a_router_the_line_begins_at_the_pc() {
        let mut targets = targets(false, false);
        targets.retain(|t| t.role != Role::Router);
        let mut world = World::new(5, targets);
        world.run(60.0);
        world.run_with(Fault::Cut(Segment::RouterProvider), 20.0);
        let said = line::within(Line::Mobile, || headline(&world.engine.snapshot()));
        assert_eq!(
            said.title,
            "الإنترنت مقطوع، والمشكلة في شبكة الجوال أو إشارتها"
        );
    }
}
