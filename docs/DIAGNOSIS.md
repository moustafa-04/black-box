# How a verdict is reached

The app pings every device on the way at the same time and asks one question: which single fault
explains best what came back? The code is in `crates/core/src/diagnosis.rs`.

```
PC ──► router ──► (middle router) ──► provider gateway ──► internet ──► game server
```

A fault in one link affects everything behind it, so the place follows from *who* is affected.
Every possible place is a hypothesis. Lost and late replies change its probability, and the
probability of the best one is the confidence that the user sees:

| Shown as | Needs |
|---|---|
| ثقة عالية | 98% and at least 5 bad results |
| ثقة متوسطة | 94% and at least 3 bad results |
| غير مؤكد | anything less |

Every line loses a packet now and then. A line is healthy as long as it loses no more than one
packet in 200, and no more than 3 in 100 replies are late, and any rate up to that is as likely as
any other. A fault is any rate above it. So a device that is a little late at times, as it always
is, does not add up to a fault however long it is watched.

These limits depend on the line. Radio waves get disturbed, and what was not understood is sent
again, so a healthy 4G line has replies that take 100 ms longer all day. A reply is late when it
takes longer than usual by 20 ms, by a quarter of the usual time (up to 50 ms), or by two and a half times
what one reply in 20 of this very line takes longer anyway, whichever is most (up to 250 ms). The app learns
that from the minutes of the last day (`crates/core/src/baseline.rs`). Only what goes up and down
from one reply to the next counts as such a habit. A line that is slow for seconds at a time is
crowded, and must not get used to it. Nor does the app get used to what wavers between the PC and
the router: that may be Wi-Fi that the user can do something about. Over Wi-Fi, up to 6 in 100
replies may be late instead, and the window says how much the Wi-Fi wavers.

Lost packets are never learned, because a weak line loses them all the time as well. Only when the
user says that the line is a mobile or radio link, it may lose one packet in 100, and a satellite
link three in 200 (`crates/core/src/line.rs`).

Nothing is said before at least 3 bad results, 100 ms apart. Until it is 95% certain that there is
a fault at all, the headline itself is "غير مؤكد". Windows from 6 seconds to 15 minutes are judged
side by side, so a short cut and a weak trickle are both found. Where a cut of a second was shows
best in the packets sent while it lasted, so these are judged on their own as well.

A device or a public server may neglect pings of its own accord while everything else gets through.
Everybody who is asked may be one of those. What it did in the 15 minutes before a fault tells what to
expect of it while something else is wrong: a server that skipped every tenth ping all along does not
turn a weak cable into the provider's fault, and one that is down for the evening does not hide
trouble with the game. One public server alone is never called a fault of the line, because the other
one shows that the line is fine.

Some devices answer only so many pings a second. In normal mode nobody notices, but in match mode
they are asked four times as often, and what they leave out looks like loss. So the first 10 seconds
of a match are a trial. What a device on the way leaves out while pings sent after it still get
through further on is held back until then. A device that leaves out a tenth or more, and clearly
more than the servers behind it, is asked once a second for the rest of the match, and those losses
are forgotten. Otherwise they were the line's and count from the beginning. A device whose limit
shows later is found in the same way, on stricter terms. Every match finds out anew, so no mistake
lasts longer than that. The place of a fault stays right even then, only the evidence grows more
slowly.

Names are a matter of their own. If the lookup fails twice, the DNS is to blame. If it works but
takes at least half a second longer than a ping, three times in a row, the DNS is slow. A slow line
makes names slow too, so this is only said while the line itself is fine, and never during a match,
because a game that runs needs no names.

Some lines have a beat: once a second, say, everything is kept back for a moment. Pings that keep
time as well would meet it again and again on the way to one server and never on the way to the
next, which looks like trouble with the first one. So the pings do not keep time. They follow each
other a little more slowly for 6 seconds and then a little faster, which moves them through a whole
second and back, and a beat meets everybody equally often (`crates/core/src/schedule.rs`).

Faults move. A router that restarts first answers nothing, then it answers while everything behind
it still does not. So the results of a running fault are also compared with the idea of two faults
in a row, in different places. If that explains them far better, the old fault is over, and the new
one is judged and recorded on its own. The sentence in the window comes from the running incident,
whose place rests on the most data, so it does not change its mind every second. A place that has
been named is taken back only when another one has become likely too.

Faults also get worse and better in the same place. How long the line was dead is what the provider
will ask about, so a line that is weak, dies for a minute and comes back weak is recorded as three
incidents. A silence counts as an outage of its own from 10 seconds on, shorter ones belong to the
weak spell around them. A single packet that got lost long before a fault does not count as its
beginning.

How bad a fault is, the share of lost packets or the added milliseconds, is said for the time since
it began. The log keeps the average over all of it, not the worst moment.

Even a weak line lets many packets through in a row now and then. So a fault only counts as gone
after a run of good packets that a line as bad as that shows once in ten thousand times. In normal
mode this takes about 3 seconds after a cut, 6 after 40% loss and 22 after 10%, in match mode 1, 3
and 10.

A fault that has stopped may be back a moment later. So the window first says that it has just gone,
and calls the line fine only after 10 quiet seconds. A fault that returns within that time is still
the same incident. For the next minute the window keeps to one sentence about it instead of changing
with every pause. That is "الإنترنت يتقطع" if nothing got through at times in the last five minutes. The
pauses count in the share of lost packets, in the window as in the log, but not in the added
milliseconds.

A crowded line is slow all the time and loses packets only when its queue overflows. The log then
gives the share that got lost from the beginning to the end of the trouble, also if the line was only
slow at last. When the replies that did come took at least 20 ms longer than usual, the lost ones got
stuck in a queue. Only when they came in time does the window speak of a weak cable, and when none
came at all, it says neither.

A line that loses one packet in a hundred looks fine for minutes at times. The log must not tell of
that twice. So a closed incident goes on if what gets lost later only means something together with
what was lost before, and no incident reaches back into the time of another one. Once a fault has
stopped for certain, by the same measure as above, its packets no longer count for the next one.

When every ping to the internet vanishes, the app also opens two web pages. If they work, pings are
blocked and the line is fine. Where pings used to work, they have to work twice, because one page
can slip through a loose cable. Where no server outside has ever answered a ping, the app waits for
this second opinion before it speaks of an outage.

## A page to sign in on

Hotels and cafés put a page of their own in front of everything until somebody signs in, and some
providers do the same when a subscription ends. Pings then fail, or get through although no page
opens. The answer of the two web pages gives it away (`crates/core/src/web.rs`): the real ones are
known exactly, and a redirect or another page in their place is a login page. A server that only
refuses is not. The app looks once after the start and on every new network, and every 5 seconds
while such a page is there. If pings get through, it takes two such answers in a row. Nothing is
recorded as an outage, and the devices up to the provider are judged as always.

## Another network

What is usual at home says nothing about the office. So every network has its own devices, route,
confirmation, kind of line and usual reply times (`enter_network` in `crates/core/src/store.rs`). A
network is told by the hardware address of its router, because half of all homes have a router at
`192.168.1.1`. Windows knows that address anyway, and only a short hash of it is stored. The same
router by cable or by Wi-Fi is the same network. Without a router, as behind a VPN, the name of the
adapter takes its place. While Windows does not know the router yet, the app waits for 10 seconds
and then goes by its address.

When the network changes, running incidents end, the windows are emptied, and nothing is claimed
before something answers. A known network is as it was. On a new one the route is searched again,
even if the user confirmed the one at home. What was measured before 0.10.0 belongs to the first
network whose router has the stored address.

## What the game's own packets add

Pings say how the line is. The packets of the game say what the match feels of it. The optional
service (`crates/traffic`) passes on what Windows notes about each of them: when, how large, which
way and which address, never what is inside. `crates/core/src/stream.rs` makes four things of it:

- **The server.** It is whichever address the game exchanges at least ten packets a second with,
  both ways, for five seconds. No address is written into the app. The match is over when both sides
  have been silent for 5 seconds, or the server alone for 10.
- **Stalls.** The server keeps sending by itself. If nothing arrives for 100 ms, or for six times
  the usual spacing if that is longer, the way here has failed for that long. A quiet stretch counts
  as a witness like the pings do, even if the server never answers one. If the game sent nothing
  either, it hung itself, and that says nothing about the line.
- **Upload or download.** A ping goes there and back, a packet of the game goes one way. If as many
  packets arrive as in the calm minute before the fault, what is lost is lost on the way there. If
  fewer arrive, by about the share of lost pings, it is lost on the way here. If the loss on both
  ways is within two to one of each other, no direction is named.
- **Which program uses the line.** The same notes count the bytes of every program. Without the
  service the app can only guess that from how much each program reads and writes, and says that it
  is an estimate.

A server that does not answer pings is not lag. The app looks for the last device before it that
does, and uses only its reply times, never its losses, because such a device drops pings as it
likes. It also answers late when it is busy, while it passes on the packets of the game in time. So
three of its answers in a row make one result, which is as late as the quickest of them. Even if
all of them are late, the device itself may have become slow. So a delay that only this device shows
is never told with more than medium confidence.

## Why it lagged at that moment

"شعرتُ بتأخّر" marks a moment. Everything measured 30 seconds before and after it is kept, and
`crates/core/src/moment.rs` looks for the reason, mostly in the 15 seconds before the key was
pressed. It takes the first of these that fits:

| Reason | When |
|---|---|
| This PC | The game sent nothing for 200 ms, the app itself had to wait 150 ms for a processor, or the processors were 95% busy for 4 seconds, and nothing on the line explains it better |
| A program on this PC | The line got slow when this PC began to use it at least twice as much as before, and enough to fill a home line. On a line that has carried five times as much without getting slow, it was not enough |
| A place on the line | The same diagnosis as in the window, over those seconds, or a known fault that was going on |
| Probably the game server | No ping was lost, but nothing came from the server for 200 ms. "غير مؤكد", because it was only once |
| Nothing | Everything answered as usual. The app says so instead of guessing |

What came right after the key still helps to find the place of a fault that went on. But there may
have been trouble twice around that time, in different places. Then the one that was seen from 10
seconds before the key until one second after it is meant, even if there is more to see of the other.

## What was wrong in a match

`crates/core/src/review.rs` counts the lags of a match and draws one conclusion. Every press of the
key is a lag, and so is every fault that nobody marked. Failed lookups of names and losses of long
packets only are left out, because a game needs neither.

One lag alone is often unsure: a cut of a second leaves few pings to go by. But a home line usually
has one weak spot, so the lags are judged together. The idea that most of them come from one place
competes with the idea that they come from anywhere, and what a single lag leaves open is decided by
the others. If more than half of the lags with a visible cause come from one place, the conclusion
names it, with the same levels of confidence as above. Below "ثقة متوسطة" it only says which one is
the most likely ("الأقرب"). If no place stands out, the conclusion says so instead of picking one.

With the service, an interruption from 200 ms on is written down even if nobody marked it, as long
as the pings around it show where it was. If the server alone fell silent for a moment, the page
mentions how often, but does not count it. Without the service, a short interruption easily falls
between two pings. In 400 pretend matches in which nobody pressed the key, the number of lags was
exactly right in 308 with the service and in 89 without it, and mostly too low in the others.

## What to do about it

Every fault comes with two or three steps (`advice.rs`). They depend on the place, on whether the line
is cut, slow or loses packets, on the kind of connection, and on the program that fills the line.

- The first step is the one that is easiest and most likely to help. Each says how to tell whether it
  did.
- The steps are common practice, not something that was measured. The app cannot see whether one has
  worked, except that the fault ends.
- If the place is doubtful, the steps do not repair anything. They tell the candidates apart.
- After a match there is advice only if most of its lags have the same reason.
- The app changes nothing itself. A button may open the page of Windows that a step is about.

## What the timeline shows

`crates/core/src/timeline.rs` reads any stretch of time in steps that fit the width of the chart.
The line is the reply time of the public server that is usually the fastest, because that says the
most about this line. If that one is silent, another one goes on with the line, shifted by the usual
difference between the two. The line stops only when nothing at all comes back.

A fault stands in the row of its place, or outlined in several rows if the place is unsure. If it was
caused by a download on this PC, it stands in the row of the PC, because the line itself was fine.
`crates/core/src/look.rs` collects what is known about a single moment. If everything answered, it
says that the line was fine, and if a few packets got lost, it says how many and that this is not
enough to call it a fault.

## Every rule and its tests

The tests run the real engine against a simulated network in virtual time. They are in
`crates/core/tests`.

| Rule | Test |
|---|---|
| Router bad: between the PC and the router | `router_bad_means_the_problem_is_between_pc_and_router` |
| Router fine, the rest bad: cable or intermediate router | `router_fine_and_the_rest_bad_means_cable_or_intermediate_router`, `a_visible_intermediate_router_separates_it_from_the_cable` |
| Router and MikroTik fine, internet bad: the provider | `router_and_provider_fine_but_internet_bad_means_the_provider`, `one_public_server_in_trouble_is_not_the_providers_fault` |
| A public server that neglects pings hides no other fault and moves none | `a_public_server_that_neglects_pings_hides_no_fault_and_moves_none`, `a_public_server_that_neglects_pings_is_not_what_was_felt`, `faults_are_located_while_a_public_server_neglects_pings` |
| A device that limits its replies to pings is no fault when a match begins, and hides none | all of `limits.rs` |
| Only the game bad: its server or the route to it | `everything_fine_except_the_game_means_the_game_server_or_its_route` |
| A hop that is silent while later hops are healthy ignores pings | `a_silent_hop_with_healthy_later_hops_is_ignoring_ping`, `a_hop_that_is_silent_from_the_start_is_never_said_to_skip_pings`, `a_hop_that_only_neglects_pings_is_not_a_fault_either`, `a_fault_next_to_a_silent_hop_is_reported_without_guessing_the_side` |
| A game server that does not answer pings is not lag | `a_game_server_that_never_answers_pings_is_not_lag` |
| Blocked pings are not an outage | `blocked_pings_are_not_called_an_outage`, `pings_that_get_blocked_later_are_told_apart_from_an_outage`, `a_loose_cable_is_not_mistaken_for_blocked_pings`, `a_line_that_is_dead_from_the_start_is_an_outage` |
| A login page is not an outage | `a_login_page_is_not_an_outage`, `a_login_page_that_lets_pings_through_is_found_too`, `a_real_outage_behind_a_login_page_is_still_one`, the tests in `web.rs` |
| Every network has a memory of its own | `every_network_has_a_route_and_habits_of_its_own`, `every_network_keeps_its_own_devices_and_settings`, `an_update_away_from_home_leaves_the_records_of_home_alone` |
| A fault that moves is blamed on its new place, and recorded as two | all of `moving.rs` |
| An outage is recorded as long as it was, whatever came before and after it | all of `outages.rs` |
| The numbers are those of the fault | `a_fault_is_said_to_be_as_large_as_it_is`, `a_long_evening_is_as_bad_as_it_was_on_average` |
| The window does not blink, and a fault that comes and goes is one incident | all of `returning.rs` |
| What a healthy line of any kind does all the time is no fault | `the_habits_of_a_healthy_line_are_no_fault`, `a_new_line_says_soon_how_much_it_wavers`, `what_a_line_always_does_is_explained` |
| A real fault on such a line is still found | `a_real_fault_stands_out_from_the_habits` |
| Faults have the name of the line | `every_kind_of_line_is_called_by_its_name`, `without_a_router_the_line_begins_at_the_pc` |
| A second router at home is not the provider | `a_second_router_at_home_is_not_the_provider` |
| A crowded line is told from a weak cable, and what it loses is counted | `a_crowded_line_is_not_taken_for_a_weak_cable`, `the_log_knows_how_much_a_crowded_line_lost` |
| No time is told of twice, and what is over does not count for what comes next | `a_weak_line_is_not_told_of_twice`, `what_is_over_does_not_count_for_what_comes_next` |
| Never conclude from a single packet | `a_single_lost_packet_never_leads_to_a_conclusion` |
| Show confidence, and "غير مؤكد" when evidence is weak | `confidence_grows_with_the_evidence`, `weak_evidence_is_called_uncertain` |
| Slow names are told of, unless the line is slow or a game runs | `names_that_are_found_late_again_and_again_are_a_problem_of_dns`, `slow_names_that_do_not_matter_are_not_told`, `a_slow_line_makes_names_slow_too`, `a_server_that_gets_slow_and_then_dies_has_failed` |
| A fast line is not said to be full of a little traffic | `a_little_traffic_does_not_fill_a_fast_line` |
| Sleep and shutdown are "no data", never an outage | all of `gaps.rs` |
| Normal mode: every target once per second, DNS every 30 s | `normal_mode_probes_every_target_once_per_second`, `dns_is_checked_every_thirty_seconds` |
| Match mode: 4 per second near, 2 per second far | `match_mode_probes_the_near_path_four_times_and_the_internet_twice` |
| Match mode comes and goes with the game | `match_mode_comes_and_goes_with_the_game` |
| The game server is found in the game's own traffic | `the_server_is_found_and_the_match_is_noted`, `people_talking_are_not_a_match`, `one_match_follows_the_other` |
| A server that does not answer pings is measured through its neighbour | `the_last_device_that_answers_stands_in_for_a_silent_server`, `the_last_device_before_the_server_only_tells_the_delay`, `a_slower_way_to_the_game_is_still_told_by_its_neighbour` |
| That neighbour can be busy without any lag | `a_router_that_is_busy_at_times_does_not_slow_down_the_game`, `a_router_that_is_busy_at_times_is_not_what_was_felt` |
| Something that happens on the line once a second is no fault of one place | `a_beat_of_the_line_is_not_taken_for_a_fault`, `a_beat_meets_every_target_equally_often` |
| Stalls in what arrives are evidence of lag | `a_server_that_stops_again_and_again_is_named`, `an_outage_between_two_pings_is_seen_by_the_stream`, `short_waits_alone_are_nothing`, `a_game_that_hangs_is_not_the_servers_fault` |
| Upload is told from download, or left open | `the_direction_that_loses_packets_is_named`, `the_lost_direction_is_told_right_or_not_at_all` |
| A line that slows down with this PC's traffic, and the program behind it | `a_line_that_slows_down_with_this_pc_is_slowed_down_by_it`, `a_download_on_this_pc_is_named` |
| The PC itself can be the reason | `a_busy_pc_is_named`, `a_pc_that_stood_still_is_not_mistaken_for_a_bad_cable` |
| A felt moment is kept with 30 seconds before and after it, and explained | `what_was_measured_around_a_moment_is_kept_with_it`, all of `moments.rs` |
| Of two troubles, the one at the time of the key is meant | `what_goes_wrong_later_is_not_what_was_felt`, `nor_is_it_what_went_wrong_some_time_before`, `a_later_outage_does_not_make_an_outage_of_what_was_felt` |
| Every lag of a match with its likely cause, and one clear conclusion | `one_clear_conclusion`, `doubtful_alone_but_clear_together`, `different_places_are_not_forced_into_one`, `a_conclusion_without_a_maybe_is_right`, all of `reviews.rs` |
| Short interruptions during a match are written down without being asked | all of `waits.rs` |
| The timeline shows faults at their place, and time without data as such | `a_fault_is_in_the_row_of_its_place_and_the_line_stops`, `an_unclear_place_takes_more_than_one_row`, `sleep_is_a_hole_and_no_outage`, `blocked_pings_are_no_outage_either`, all of `timeline.rs` |
| Clicking any moment shows its details | `a_look_at_a_fault_shows_where_the_answers_stop`, `a_look_at_a_quiet_moment_says_so`, `a_look_at_nothing_says_why`, `the_details_of_every_event_are_about_that_event` |
| In parallel | `waiting_for_one_target_does_not_hold_up_the_others` |
| Raw data for 7 days, minute summaries for a year | `raw_data_lives_seven_days_and_summaries_one_year` |

## How often it is right

`calibration.rs` runs 144 random faults of each kind in each mode and counts how often the right
place was named, how often the place was left open, and how often a wrong one was named.

| Fault | Right, normal mode | Right, match mode |
|---|---|---|
| Cut for 1 s | 21% | 84% |
| Cut for 2 s | 49% | 100% |
| Cut for 5 or 30 s | 100% | 100% |
| 40 or 100 ms slower | 100% | 100% |
| 30% loss for 1 min | 99% | 100% |
| 10% loss for 2 min | 98% | 100% |
| 5% loss for 3 min | 82% | 99% |
| 2% loss for 10 min | 79% | 97% |

The rest was left open or not noticed at all, but almost never put in a wrong place. One ping per
second is too few to place a cut of a second or two, so only match mode can do that. "High
confidence" named a wrong place in 2 of about 1,090 incidents in normal mode and in none of about
1,380 in match mode. The test fails if that share ever exceeds 1%. Four simulated days on a healthy
line with a stray loss in every thousand packets raise no alarm.

A public server that neglects 5% of the pings, or all of them, changes little as long as there is
another one and the game to compare it with. In match mode the right place was named in 98% of the
same faults either way, and a wrong one with high confidence in 3 of about 2,730 incidents.

With the service listening, 432 runs with 5 to 40% loss in one direction or both never named the
wrong one. Lost upload was named in 142 of 144, lost download in 119 of 144, and the rest was left
open.

An outage of a minute is recorded as 58 to 61 seconds on average, whether the line was fine around
it, slow, or losing up to 60% of the packets. The worst single result was 7 seconds off, and one of
360 outages did not stand out from a line that lost 60% anyway. On a line that loses 80%, every
tenth one does not, and counts as part of that.

A weak line takes time to notice. In normal mode, the window speaks of 30% loss after 6 seconds on
average and of 10% after 13, in match mode after 3 and 6. A cut of three seconds or more is noticed
within 3 seconds.

After a minute in normal mode, 30% loss is shown as 30% on average, give or take 3, and a delay of
90 ms as 90 ms, give or take 3. A weak trickle looks worse at first, because it is noticed when it
happens to be at its worst: 5% loss is shown as 9% after 20 seconds and as 5% after two minutes.

In 3,200 pretend matches with one to six troubles of 0.2 to 4 seconds each, 1,477 conclusions had
high confidence and 599 medium confidence. All but two of these named the place where most of the
lags that they count came from. Of those that only say "الأقرب", 87% did. The number in a conclusion
can still be off by one: where four of five lags came from one place, 0.6% of the lags counted with
high and 2.3% of those counted with medium confidence came from elsewhere, and where the places were
random, 5.3% and 7.9%.

These are results on a simulated network. A real line can behave in ways the simulation does not
know.

## What it cannot know

- How fast a line usually is, while the app is new on it. It takes the reply times of the first
  minutes for usual. A line that is slow at that time does not look slow until it has been faster.
- What kind of line it is. The user can say it, and it decides what a fault is called. Without that,
  the app speaks of the line to the provider.
- What lies on the way inside a VPN. The app says when the PC uses one. Two servers of the same VPN
  are one network to it, because the adapter is the same.
- That a phone is the same hotspot as last time, if it changes its hardware address. Then it counts
  as a new network.
- An intermediate router that only passes traffic through, like a switch, does not show up on the
  route. A fault there looks exactly like a fault in the cable.
- Other devices at home can fill the line. That looks similar to a weak cable, but it usually makes
  replies slower before it loses them. The app says which of the two it resembles.
- Pings show that a packet or its answer was lost, not on which of the two ways. Only the service
  can tell that, and only during a match.
- What the game does inside. If everything arrives in time and it still pulls the player back, the
  reason is not on the line, and the app says that it found nothing.
- What the game shows as its own ping. It is measured by the game with its own packets, so it does
  not have to equal the number in the small window.
