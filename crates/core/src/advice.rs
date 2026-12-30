//! What the user can do about a fault, depending on where it comes from. The easiest and most
//! promising step comes first. The app itself changes nothing: it cannot know what else depends on
//! a router or a program.

use crate::diagnosis::{FaultKind, Hint, Level, Segment};
use crate::engine::{FindingView, Snapshot, State};
use crate::incident::Incident;
use crate::line::{self, Line};
use crate::moment::{Cause, Moment};
use crate::pc::{Load, Part, Usage};
use crate::text::isolate;
use crate::{tr, trf};
use serde::{Deserialize, Serialize};

/// A page of Windows that helps with a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    Network,
    Wifi,
    Tasks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub text: String,
    /// Why it may help, or how to tell whether it did.
    pub why: String,
    pub opens: Option<Page>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Advice {
    pub title: String,
    /// The first one is the first to try.
    pub steps: Vec<Step>,
}

/// Where trouble comes from, as far as it matters for getting rid of it.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Line {
        kind: FaultKind,
        segments: Vec<Segment>,
        hint: Option<Hint>,
        level: Level,
        /// This PC hardly used the line while it was crowded.
        others: bool,
    },
    /// A program on this PC filled the line.
    OwnTraffic(Option<Usage>),
    /// This PC was too busy, or stood still.
    Pc(Option<Load>),
    /// Windows says that there is no network at all.
    Unplugged,
}

impl Source {
    /// What is wrong right now, or was until a moment ago.
    pub fn of_now(snapshot: &Snapshot) -> Option<Source> {
        match (snapshot.state, &snapshot.finding) {
            (State::Disconnected, _) => Some(Source::Unplugged),
            (State::Problem | State::Uncertain | State::Settling, Some(finding)) => {
                Some(Source::of_finding(finding))
            }
            // The line is fine, but the game may not be.
            (State::Healthy, _) => snapshot.strained.clone().map(|load| Source::Pc(Some(load))),
            _ => None,
        }
    }

    fn of_finding(finding: &FindingView) -> Source {
        match finding.own_traffic() {
            Some(usage) => Source::OwnTraffic(Some(usage.clone())),
            None => Source::Line {
                kind: finding.kind,
                segments: finding.segments.clone(),
                hint: finding.hint,
                level: finding.level,
                others: by_others(finding.usage.as_ref()),
            },
        }
    }

    pub fn of_incident(incident: &Incident) -> Source {
        if incident.is_homemade() {
            return Source::OwnTraffic(incident.usage.clone());
        }
        Source::Line {
            kind: incident.kind,
            segments: incident.segments.clone(),
            hint: incident.hint,
            level: incident.level,
            others: by_others(incident.usage.as_ref()),
        }
    }

    pub fn of_moment(moment: &Moment) -> Option<Source> {
        let verdict = moment.verdict.as_ref()?;
        let usage = verdict.facts.usage.as_ref();
        match &verdict.cause {
            Cause::Line {
                kind,
                segments,
                hint,
            } => Some(Source::Line {
                kind: *kind,
                segments: segments.clone(),
                hint: *hint,
                level: verdict.level,
                others: by_others(usage),
            }),
            Cause::OwnTraffic => Some(Source::OwnTraffic(usage.cloned())),
            Cause::Pc => Some(Source::Pc(verdict.facts.load.clone())),
            Cause::Nothing | Cause::Unknown => None,
        }
    }
}

fn by_others(usage: Option<&Usage>) -> bool {
    usage.is_some_and(|usage| usage.part == Part::None)
}

pub fn advise(source: &Source) -> Advice {
    let steps = match source {
        Source::Unplugged => unplugged(),
        Source::Pc(load) => busy_pc(load.as_ref()),
        Source::OwnTraffic(usage) => own_traffic(usage.as_ref()),
        Source::Line {
            kind: FaultKind::Dns,
            ..
        } => names(),
        Source::Line {
            kind,
            segments,
            hint,
            level,
            others,
        } => match (&segments[..], level) {
            ([place], Level::Medium | Level::High) => {
                let trouble = Trouble::of(*kind, *hint);
                at(*place, trouble, *hint == Some(Hint::Wifi), *others)
            }
            _ => narrow_down(segments),
        },
    };
    Advice {
        title: title(source).to_owned(),
        steps,
    }
}

fn title(source: &Source) -> &'static str {
    match source {
        Source::Line {
            kind,
            segments,
            level,
            ..
        } if *kind != FaultKind::Dns => match (&segments[..], level) {
            ([Segment::Provider | Segment::Game], Level::Medium | Level::High) => tr!(
                "العطل خارج بيتك، وهذا ما تستطيع فعله",
                "The fault is outside your home. This is what you can do"
            ),
            ([_], Level::Medium | Level::High) => solution(),
            _ => tr!("لمعرفة المكان بدقة", "To find out where exactly"),
        },
        _ => solution(),
    }
}

fn solution() -> &'static str {
    tr!("الحل المقترح", "What to do")
}

/// How the line is bad, as far as it makes a difference for what to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    Cut,
    Slow,
    Lossy,
}

impl Trouble {
    fn of(kind: FaultKind, hint: Option<Hint>) -> Trouble {
        match (kind, hint) {
            (FaultKind::Outage, _) | (_, Some(Hint::Cut)) => Trouble::Cut,
            (FaultKind::Delay, _) | (_, Some(Hint::Congestion)) => Trouble::Slow,
            _ => Trouble::Lossy,
        }
    }
}

// ---- the steps --------------------------------------------------------------------------------

fn step(text: &str, why: &str) -> Step {
    Step {
        text: text.to_owned(),
        why: why.to_owned(),
        opens: None,
    }
}

impl Step {
    fn opening(self, page: Page) -> Step {
        Step {
            opens: Some(page),
            ..self
        }
    }
}

fn at(place: Segment, trouble: Trouble, wifi: bool, others: bool) -> Vec<Step> {
    match place {
        Segment::PcRouter if wifi => over_wifi(),
        Segment::PcRouter => to_the_router(trouble),
        Segment::RouterMiddle => between_routers(trouble),
        Segment::RouterProvider | Segment::MiddleProvider => match trouble {
            Trouble::Slow => crowded(others),
            _ => on_the_line(trouble),
        },
        Segment::Provider => at_the_provider(trouble),
        Segment::Game => at_the_game(),
        Segment::Dns => names(),
    }
}

fn unplugged() -> Vec<Step> {
    vec![
        step(
            tr!(
                "ثبّت كبل الشبكة في جهازك وفي الراوتر، أو اتصل بالواي فاي",
                "Push the network cable in at your PC and at the router, or connect to Wi-Fi"
            ),
            tr!(
                "إذا كان الكبل موصولًا يضيء ضوء صغير عند مدخله.",
                "A small light beside the socket is on when the cable is connected."
            ),
        )
        .opening(Page::Network),
        step(
            tr!(
                "تأكد من أن الراوتر يعمل، ثم جرّب مدخلًا آخر فيه",
                "Make sure that the router is on, then try another socket of it"
            ),
            tr!(
                "قد يتعطل مدخل واحد وتبقى المداخل الأخرى سليمة.",
                "One socket can be broken while the others still work."
            ),
        ),
        step(
            tr!(
                "أعد تشغيل الراوتر وانتظر دقيقتين",
                "Restart the router and wait for two minutes"
            ),
            tr!(
                "يحل هذا المشكلة إذا لم يعطِ الراوتر جهازك عنوانًا.",
                "This helps if the router gave your PC no address."
            ),
        ),
    ]
}

fn busy_pc(load: Option<&Load>) -> Vec<Step> {
    let culprit = load.and_then(Load::culprit).map(isolate);
    let close = match culprit {
        Some(name) => trf!(
            "أغلق {} قبل اللعب إن كنت لا تحتاجه",
            "Close {} before you play, if you do not need it",
            name
        ),
        None => tr!(
            "أغلق البرامج التي لا تحتاجها أثناء اللعب",
            "Close the programs that you do not need while you play"
        )
        .to_owned(),
    };
    vec![
        step(
            &close,
            tr!("كان المعالج مشغولًا، فتأخرت اللعبة نفسها لا الإنترنت.", "The processor was busy, so the game itself was late and not the internet."),
        )
        .opening(Page::Tasks),
        step(
            tr!("حدّد سقفًا لعدد الإطارات في اللعبة، وخفّف إعدادات الرسوم", "Set a limit for the frame rate in the game, and lower its graphics settings"),
            tr!("سقف أقل بقليل مما يصل إليه جهازك يترك للمعالج وقتًا لحزم الشبكة.", "A limit a little below what your PC reaches leaves the processor time for the network."),
        ),
        step(
            tr!("أجّل التحديثات وفحص الفيروسات إلى ما بعد اللعب", "Leave updates and virus scans for after the game"),
            tr!("تعمل في الخلفية وتأخذ المعالج دون أن تلاحظها.", "They run in the background and take the processor without being noticed."),
        ),
    ]
}

fn own_traffic(usage: Option<&Usage>) -> Vec<Step> {
    let what = match usage.map(|usage| usage.up_kbps > usage.down_kbps) {
        Some(true) => tr!("الرفع", "the upload"),
        Some(false) => tr!("التنزيل", "the download"),
        None => tr!("التنزيل أو الرفع", "the download or upload"),
    };
    let pause = match usage.and_then(|usage| usage.program.as_deref()) {
        Some(program) => trf!(
            "أوقف {} مؤقتًا في {}",
            "Pause {} in {}",
            what,
            isolate(program)
        ),
        None => trf!("أوقف {} مؤقتًا", "Pause {} for now", what),
    };
    vec![
        step(
            &pause,
            tr!("يجب أن يعود زمن الاستجابة إلى المعتاد خلال ثوانٍ. إذا لم يعد فالسبب شيء آخر.", "The reply time should be back to normal within seconds. If it is not, the reason is something else."),
        )
        .opening(Page::Tasks),
        step(
            tr!("حدّد سرعة البرنامج من إعداداته بنحو 80% من سرعة خطك", "Limit the speed of the program in its settings to about 80% of your line"),
            tr!("في Steam وBattle.net وغيرهما خيار لذلك. يبقى للعبة مكان على الخط.", "Steam, Battle.net and others have an option for it. The game then keeps room on the line."),
        ),
        manage_queue(),
    ]
}

/// The only lasting cure for a line that gets slow when it is full.
fn manage_queue() -> Step {
    step(
        tr!("فعّل QoS أو SQM في الراوتر إن وُجد، بسرعة أقل من خطك بنحو 10%", "Turn on QoS or SQM in the router if it has that, at about 10% below the speed of your line"),
        tr!("هذا هو الحل الدائم: لا تنتظر حزم اللعبة خلف التنزيلات من أي جهاز.", "This is the lasting cure: packets of the game no longer wait behind the downloads of any device."),
    )
}

fn crowded(others: bool) -> Vec<Step> {
    let why = match others {
        true => tr!(
            "جهازك لا يكاد يستخدم الخط، فالأقرب أن السبب جهاز آخر في البيت.",
            "Your PC hardly uses the line, so another device at home is the likely reason."
        ),
        false => tr!(
            "إذا تحسّن زمن الاستجابة فورًا فقد عرفت السبب.",
            "If the reply time gets better at once, you have found the reason."
        ),
    };
    let mut steps = vec![step(
        tr!(
            "أوقف التنزيل والبث على الهواتف والتلفاز وبقية الأجهزة",
            "Stop downloads and streaming on phones, TVs and other devices"
        ),
        why,
    )];
    steps.push(manage_queue());
    steps.push(match line::current() {
        Line::Mobile => step(
            tr!("انقل جهاز الشبكة قرب نافذة، وجرّب بين 4G و5G من إعداداته", "Move the mobile router to a window, and try both 4G and 5G in its settings"),
            tr!("يتصل حينها ببرج أو تردد أقل ازدحامًا في بعض الأماكن.", "In some places it then uses a tower or a band that is less crowded."),
        ),
        _ => step(
            tr!("إذا تكرر هذا كل مساء دون استخدام في البيت فاتصل بالمزوّد", "If this happens every evening without use at home, call the provider"),
            tr!("الازدحام في ساعات الذروة عند المزوّد لا يُحل من البيت. الخط الزمني يبيّن الأوقات.", "Crowding at peak hours on the provider's side cannot be solved at home. The timeline shows the times."),
        ),
    });
    steps
}

fn over_wifi() -> Vec<Step> {
    vec![
        step(
            tr!("صِل جهازك بالراوتر بكبل، ولو للتجربة", "Connect your PC to the router with a cable, at least for a try"),
            tr!("إذا اختفت المشكلة فالواي فاي هو السبب، والكبل هو الحل الأفضل للعب.", "If the problem goes away, Wi-Fi is the reason, and the cable is the best cure for playing."),
        ),
        step(
            tr!("اتصل بشبكة 5 GHz بدل 2.4 GHz", "Use the 5 GHz network instead of 2.4 GHz"),
            tr!("شبكة 2.4 GHz يشاركك فيها الجيران والبلوتوث.", "Neighbours and Bluetooth share 2.4 GHz with you."),
        )
        .opening(Page::Wifi),
        step(
            tr!("قرّب الجهاز من الراوتر، أو ارفع الراوتر عن الأرض بعيدًا عن المعدن", "Bring the PC closer to the router, or put the router higher and away from metal"),
            tr!("كل جدار بينهما يضعف الإشارة.", "Every wall between them weakens the signal."),
        ),
    ]
}

fn to_the_router(trouble: Trouble) -> Vec<Step> {
    let restart = step(
        tr!("أعد تشغيل الراوتر وانتظر دقيقتين", "Restart the router and wait for two minutes"),
        tr!("إذا عادت المشكلة بعد أيام في كل مرة فالراوتر نفسه ضعيف أو ساخن.", "If the problem comes back after some days each time, the router itself is weak or too hot."),
    );
    let cable = step(
        tr!("بدّل الكبل بين جهازك والراوتر، ثم جرّب مدخلًا آخر في الراوتر", "Replace the cable between your PC and the router, then try another socket of the router"),
        tr!("كبل مثني أو طرف مرتخٍ يُضيع الحزم دون أن ينقطع تمامًا.", "A bent cable or a loose connector loses packets without being cut completely."),
    );
    let driver = step(
        tr!(
            "حدّث تعريف كرت الشبكة، وعطّل فيه خيار توفير الطاقة",
            "Update the driver of the network adapter, and turn off its power saving"
        ),
        tr!(
            "بعض الكروت تنام للحظات أثناء اللعب.",
            "Some adapters fall asleep for moments during play."
        ),
    )
    .opening(Page::Network);
    match trouble {
        Trouble::Slow => vec![restart, cable, driver],
        Trouble::Cut | Trouble::Lossy => vec![cable, restart, driver],
    }
}

fn between_routers(trouble: Trouble) -> Vec<Step> {
    let restart = step(
        tr!(
            "أعد تشغيل الراوتر الوسيط ثم راوترك",
            "Restart the middle router, then your own"
        ),
        tr!(
            "انتظر دقيقتين بينهما، حتى يجد الثاني الأول جاهزًا.",
            "Wait for two minutes in between, so that the second one finds the first one ready."
        ),
    );
    let cable = step(
        tr!(
            "افحص الكبل بين الراوترين وبدّله إن أمكن",
            "Check the cable between the two routers, and replace it if you can"
        ),
        tr!(
            "إذا كانا موصولين لاسلكيًا فقرّب أحدهما من الآخر.",
            "If they are connected by radio, bring them closer together."
        ),
    );
    let bypass = step(
        tr!(
            "صِل جهازك بالراوتر الوسيط مباشرة للتجربة",
            "Connect your PC to the middle router directly, as a test"
        ),
        tr!(
            "إذا اختفت المشكلة فالسبب راوترك أو الكبل بينهما.",
            "If the problem goes away, your router or the cable between them is the reason."
        ),
    );
    match trouble {
        Trouble::Slow => vec![restart, bypass, cable],
        Trouble::Cut | Trouble::Lossy => vec![cable, restart, bypass],
    }
}

/// A line that is cut or loses packets.
fn on_the_line(trouble: Trouble) -> Vec<Step> {
    let restart = step(
        tr!(
            "افصل كهرباء المودم والراوتر 30 ثانية، ثم شغّل المودم أولًا",
            "Unplug the modem and the router for 30 seconds, then start the modem first"
        ),
        tr!(
            "يتصل الخط من جديد. انتظر حتى تثبت الأضواء.",
            "The line connects anew. Wait until the lights are steady."
        ),
    );
    let look = match line::current() {
        Line::Fiber => step(
            tr!("افحص سلك الألياف: لا ثنية حادة فيه، وطرفه ثابت في مكانه", "Check the fiber: no sharp bends, and its connector sits firmly"),
            tr!("لا تنظر في طرفه ولا تنظّفه بيدك. إذا كان ضوء LOS أحمر فالإصلاح على المزوّد.", "Do not look into its end or clean it by hand. If the LOS light is red, the provider has to repair it."),
        ),
        Line::Dsl => step(
            tr!("صِل الراوتر بمقبس الهاتف الأول مباشرة، بفلتر جديد ودون وصلات", "Connect the router straight to the first phone socket, with a new filter and no extensions"),
            tr!("إذا اختفت المشكلة فالسبب أسلاك الهاتف داخل البيت.", "If the problem goes away, the phone wires inside your home are the reason."),
        ),
        Line::Coax => step(
            tr!("شدّ طرفي الكيبل بيدك، وأزل أي موزّع بين الجدار والمودم", "Tighten both ends of the cable by hand, and remove any splitter between the wall and the modem"),
            tr!("الموزّع والطرف المرتخي أكثر أسباب الضياع في هذا النوع.", "Splitters and loose ends are the most common reasons for loss on such lines."),
        ),
        Line::Mobile => step(
            tr!("انقل جهاز الشبكة قرب نافذة في جهة أخرى من البيت", "Move the mobile router to a window on another side of your home"),
            tr!("راقب قوة الإشارة في إعداداته، وتأكد من أن الباقة لم تنتهِ.", "Watch the signal strength in its settings, and make sure that the data plan is not used up."),
        ),
        Line::Satellite => step(
            tr!("تأكد من أن السماء مكشوفة أمام الطبق، دون شجر أو مبنى أو ثلج", "Make sure that the dish has a clear view of the sky, without trees, buildings or snow"),
            tr!("تطبيق المزوّد يعرض ما يحجب الطبق. وإذا كان السبب مطرًا غزيرًا فسيزول معه.", "The app of the provider shows what is in the way. If heavy rain is the reason, it ends with the rain."),
        ),
        Line::Radio => step(
            tr!("تأكد من أن الهوائي يصله التيار ولم يتحرك من مكانه", "Make sure that the antenna has power and has not moved"),
            tr!("لا تصعد إلى السطح في الريح أو المطر. إعادة توجيهه عمل المزوّد.", "Do not climb the roof in wind or rain. Pointing it again is the provider's job."),
        ),
        Line::Cable => step(
            tr!("افحص الكبل إلى المزوّد وطرفيه، وتأكد من أن الراوتر الوسيط يعمل", "Check the cable to the provider and both of its ends, and make sure that the middle router is on"),
            tr!("الكبل الطويل يتلف غالبًا عند الأطراف وحيث يمر في الخارج.", "A long cable mostly breaks at its ends and where it runs outdoors."),
        ),
        Line::Unknown => step(
            tr!("شدّ كل كبل بين الجدار والمودم والراوتر", "Push in every cable between the wall, the modem and the router"),
            tr!("اختر نوع اتصالك في الإعدادات لتحصل على خطوة أدق.", "Choose your kind of connection in the settings to get a more exact step."),
        ),
    };
    let call = step(
        tr!("إذا بقيت المشكلة فاتصل بالمزوّد واطلب فحص الخط", "If the problem stays, call the provider and ask for a check of the line"),
        tr!("قل له إن الراوتر يرد دائمًا وما بعده لا، واذكر الأوقات من الخط الزمني.", "Say that your router always answers and what is behind it does not, and give the times from the timeline."),
    );
    match trouble {
        // Whoever restarts first may have to do it twice.
        Trouble::Lossy => vec![look, restart, call],
        Trouble::Cut | Trouble::Slow => vec![restart, look, call],
    }
}

fn at_the_provider(trouble: Trouble) -> Vec<Step> {
    let call = step(
        tr!(
            "اتصل بالمزوّد وقل إن العطل بعد جهازه الأول، لا في بيتك",
            "Call the provider and say that the fault is behind its first device, not in your home"
        ),
        tr!(
            "اذكر الأوقات من الخط الزمني. هذا يوفّر عليك تجارب إعادة التشغيل معه.",
            "Give the times from the timeline. This saves you from trying restarts with them."
        ),
    );
    let restart = step(
        tr!("أعد تشغيل المودم والراوتر مرة واحدة فقط", "Restart the modem and the router, but only once"),
        tr!("قد يعطيك المزوّد طريقًا آخر. إذا لم يتغير شيء فلا فائدة من التكرار.", "The provider may give you another route. If nothing changes, there is no use in doing it again."),
    );
    match trouble {
        Trouble::Cut => vec![
            step(
                tr!("انتظر قليلًا، وتابع صفحة أعطال المزوّد من هاتفك", "Wait a little, and look at the provider's status page on your phone"),
                tr!("مثل هذا العطل يصيب الحي كله غالبًا، ويصلحه المزوّد وحده.", "Such a fault often hits the whole neighbourhood, and only the provider can repair it."),
            ),
            restart,
            call,
        ],
        Trouble::Slow => vec![
            step(
                tr!("تأكد أولًا من أنه لا يوجد تنزيل كبير في البيت", "First make sure that there is no large download at home"),
                tr!("يظهر أحيانًا كأنه بطء عند المزوّد.", "It sometimes looks like a slow provider."),
            ),
            step(
                tr!("العب خارج ساعات الذروة إن أمكن", "Play outside the peak hours if you can"),
                tr!("ازدحام المزوّد يكون غالبًا في المساء. قارن الأوقات في الخط الزمني.", "Providers are mostly crowded in the evening. Compare the times in the timeline."),
            ),
            call,
        ],
        Trouble::Lossy => vec![restart, call],
    }
}

fn at_the_game() -> Vec<Step> {
    vec![
        step(
            tr!("أنهِ المباراة ثم ابحث عن مباراة جديدة", "Finish the match, then look for a new one"),
            tr!("تنتقل غالبًا إلى خادم آخر، فإذا اختفت المشكلة فالسبب الخادم الأول.", "You mostly get another server. If the problem goes away, the first one was the reason."),
        ),
        step(
            tr!("تأكد من أن منطقة اللعب هي الأقرب إليك", "Make sure that the region of the game is the nearest one"),
            tr!("في Overwatch تختارها من Battle.net قبل تشغيل اللعبة.", "For Overwatch, you choose it in Battle.net before you start the game."),
        ),
        step(
            tr!("تابع صفحة حالة خوادم اللعبة", "Look at the status page of the game's servers"),
            tr!("إنترنتك سليم، فلا تغيّر شيئًا في الراوتر بسبب هذا.", "Your internet is fine, so do not change anything in the router because of this."),
        ),
    ]
}

fn names() -> Vec<Step> {
    vec![
        step(
            tr!("غيّر خادم DNS في ويندوز إلى 1.1.1.1 والبديل إلى 8.8.8.8", "Change the DNS server in Windows to 1.1.1.1, and the second one to 8.8.8.8"),
            tr!("من صفحة الشبكة: خصائص الاتصال، ثم تعيين خادم DNS. دوّن القديم لتعود إليه إن أردت.", "On the network page: properties of the connection, then DNS server assignment. Note the old one, in case you want it back."),
        )
        .opening(Page::Network),
        step(
            tr!("أعد تشغيل الراوتر", "Restart the router"),
            tr!("هو من يجيب عن أسماء المواقع عادةً، وقد يتوقف عن ذلك وحده.", "It is usually the one that answers for the names, and it may stop doing only that."),
        ),
    ]
}

/// The place is not known for sure. These steps tell the candidates apart, the nearest one first.
fn narrow_down(segments: &[Segment]) -> Vec<Step> {
    let mut steps = Vec::new();
    if segments.contains(&Segment::PcRouter) {
        steps.push(step(
            tr!(
                "جرّب كبلًا آخر بين جهازك والراوتر، أو كبلًا بدل الواي فاي",
                "Try another cable between your PC and the router, or a cable instead of Wi-Fi"
            ),
            tr!(
                "إذا بقيت المشكلة فهي بعد الراوتر.",
                "If the problem stays, it is behind the router."
            ),
        ));
    }
    if segments
        .iter()
        .any(|s| !matches!(s, Segment::PcRouter | Segment::Game | Segment::Dns))
    {
        steps.push(step(
            tr!("أعد تشغيل المودم والراوتر مرة واحدة", "Restart the modem and the router once"),
            tr!("إذا اختفت المشكلة فالسبب في البيت أو في اتصال الخط، لا عند المزوّد.", "If the problem goes away, the reason is at home or in the connection of the line, not at the provider."),
        ));
    }
    if segments.contains(&Segment::Game) {
        steps.push(step(
            tr!("ابحث عن مباراة جديدة", "Look for a new match"),
            tr!(
                "إذا اختفت المشكلة فالسبب خادم اللعبة.",
                "If the problem goes away, the game server is the reason."
            ),
        ));
    }
    steps.push(step(
        tr!(
            "اترك البرنامج يقيس قبل أن تغيّر شيئًا كبيرًا",
            "Let the app go on measuring before you change anything big"
        ),
        tr!(
            "يتضح المكان عندما تتكرر المشكلة.",
            "The place becomes clear when the problem comes back."
        ),
    ));
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::{within, Language};
    use crate::sim::{targets, Fault, World};
    use Segment::*;

    fn line(kind: FaultKind, place: Segment, hint: Option<Hint>) -> Source {
        Source::Line {
            kind,
            segments: vec![place],
            hint,
            level: Level::High,
            others: false,
        }
    }

    fn first(source: &Source) -> String {
        advise(source).steps[0].text.clone()
    }

    fn usage(program: Option<&str>) -> Usage {
        Usage {
            down_kbps: 40_000.0,
            up_kbps: 100.0,
            program: program.map(str::to_owned),
            exact: true,
            part: Part::Cause,
        }
    }

    #[test]
    fn there_is_something_to_do_about_everything() {
        let kinds = [
            FaultKind::Delay,
            FaultKind::LargeLoss,
            FaultKind::Stall,
            FaultKind::Loss,
            FaultKind::Outage,
        ];
        let places = [
            PcRouter,
            RouterMiddle,
            MiddleProvider,
            RouterProvider,
            Provider,
            Game,
        ];
        let hints = [
            None,
            Some(Hint::WeakLink),
            Some(Hint::Congestion),
            Some(Hint::Cut),
            Some(Hint::Wifi),
        ];
        let mut all = vec![
            Source::Unplugged,
            Source::Pc(None),
            Source::OwnTraffic(None),
            Source::OwnTraffic(Some(usage(None))),
            line(FaultKind::Dns, Dns, None),
        ];
        for kind in kinds {
            for place in places {
                all.extend(hints.map(|hint| line(kind, place, hint)));
            }
        }
        for kind in Line::ALL {
            crate::line::within(kind, || {
                for source in &all {
                    let arabic = within(Language::Arabic, || advise(source));
                    let english = within(Language::English, || advise(source));
                    assert!((2..=3).contains(&arabic.steps.len()), "{source:?}");
                    assert_eq!(arabic.steps.len(), english.steps.len());
                    for step in &english.steps {
                        let words = format!("{} {}", step.text, step.why);
                        let arabic = |c| ('\u{600}'..='\u{6ff}').contains(&c);
                        assert!(!words.contains(arabic), "{words}");
                        assert!(
                            !step.text.ends_with('.') && step.why.ends_with('.'),
                            "{words}"
                        );
                    }
                    let mut texts: Vec<_> = arabic.steps.iter().map(|s| &s.text).collect();
                    texts.dedup();
                    assert_eq!(texts.len(), arabic.steps.len(), "{source:?}");
                }
            });
        }
    }

    #[test]
    fn the_first_step_fits_the_source() {
        within(Language::English, || {
            let weak = Some(Hint::WeakLink);
            let loss = |place, hint| first(&line(FaultKind::Loss, place, hint));
            assert!(loss(PcRouter, weak).starts_with("Replace the cable"));
            assert!(loss(PcRouter, Some(Hint::Wifi)).contains("with a cable"));
            assert!(loss(Game, None).contains("look for a new one"));
            let slow = line(FaultKind::Delay, RouterProvider, Some(Hint::Congestion));
            assert!(first(&slow).starts_with("Stop downloads"));
            let program = Source::OwnTraffic(Some(usage(Some("steam.exe"))));
            assert!(first(&program).contains("steam.exe"));
        });
    }

    #[test]
    fn every_kind_of_line_gets_its_own_step() {
        let mut seen = Vec::new();
        for kind in Line::ALL {
            let source = line(FaultKind::Loss, RouterProvider, Some(Hint::WeakLink));
            let step = crate::line::within(kind, || first(&source));
            assert!(!seen.contains(&step), "{step}");
            seen.push(step);
        }
    }

    #[test]
    fn a_doubtful_place_is_narrowed_down_and_not_repaired() {
        let source = Source::Line {
            kind: FaultKind::Loss,
            segments: vec![RouterProvider, Provider],
            hint: None,
            level: Level::High,
            others: false,
        };
        let advice = within(Language::English, || advise(&source));
        assert_eq!(advice.title, "To find out where exactly");
        assert!(!advice.steps.iter().any(|s| s.text.contains("call")));
    }

    #[test]
    fn a_healthy_line_needs_no_advice() {
        let mut world = World::new(3, targets(false, false));
        world.run(60.0);
        assert_eq!(Source::of_now(&world.engine.snapshot()), None);
        world.run_with(Fault::Cut(RouterProvider), 15.0);
        let source = Source::of_now(&world.engine.snapshot()).unwrap();
        let advice = within(Language::English, || advise(&source));
        assert!(advice.steps[0].text.contains("30 seconds"), "{advice:?}");
    }
}
