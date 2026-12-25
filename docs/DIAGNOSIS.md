# How a verdict is reached

The app pings every device on the way at the same time and asks one question: which single fault
explains best what came back? The code is in `crates/core/src/diagnosis.rs`.

```
PC ──► router ──► (middle router) ──► provider's device ──► internet ──► game server
```

A fault in one link affects everything behind it, so the place follows from *who* is affected.
Every possible place is a hypothesis. Lost and late replies change its probability, and the
probability of the best one is the confidence that the user sees:

| Shown as | Needs |
|---|---|
| ثقة عالية | 98% and at least 5 bad results |
| ثقة متوسطة | 94% and at least 3 bad results |
| غير مؤكد | anything less |

Nothing is said before at least 3 bad results, 100 ms apart. Until it is 95% certain that there is
a fault at all, the headline itself is "غير مؤكد". Windows from 6 seconds to 15 minutes are judged
side by side, so a short cut and a weak trickle are both found. Where a cut of a second was shows
best in the packets sent while it lasted, so these are judged on their own as well.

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
mode this takes about 3 seconds after a cut, 5 after 40% loss and 21 after 10%, in match mode 2, 3
and 10.

A fault that has stopped may be back a moment later. So the window first says that it has just gone,
and calls the line fine only after 10 quiet seconds. A fault that returns within that time is still
the same incident. For the next minute the window keeps to one sentence about it, "النت يتقطع" where
nothing got through at times, instead of changing with every pause. The pauses count in the share of
lost packets, in the window as in the log, but not in the added milliseconds.

When every ping to the internet vanishes, the app also opens two web pages. If they work, pings are
blocked and the line is fine. Where pings used to work, they have to work twice, because one page
can slip through a loose cable. Where no server outside has ever answered a ping, the app waits for
this second opinion before it speaks of an outage.

## Every rule and its tests

The tests run the real engine against a simulated network in virtual time. They are in
`crates/core/tests`.

| Rule | Test |
|---|---|
| Router bad: between the PC and the router | `router_bad_means_the_problem_is_between_pc_and_router` |
| Router fine, the rest bad: cable or intermediate router | `router_fine_and_the_rest_bad_means_cable_or_intermediate_router`, `a_visible_intermediate_router_separates_it_from_the_cable` |
| Router and MikroTik fine, internet bad: the provider | `router_and_provider_fine_but_internet_bad_means_the_provider`, `one_public_server_in_trouble_is_not_the_providers_fault` |
| Only the game bad: its server or the route to it | `everything_fine_except_the_game_means_the_game_server_or_its_route` |
| A hop that is silent while later hops are healthy ignores pings | `a_silent_hop_with_healthy_later_hops_is_ignoring_ping`, `a_hop_that_is_silent_from_the_start_is_never_said_to_skip_pings`, `a_hop_that_only_neglects_pings_is_not_a_fault_either`, `a_fault_next_to_a_silent_hop_is_reported_without_guessing_the_side` |
| A game server that does not answer pings is not lag | `a_game_server_that_never_answers_pings_is_not_lag` |
| Blocked pings are not an outage | `blocked_pings_are_not_called_an_outage`, `pings_that_get_blocked_later_are_told_apart_from_an_outage`, `a_loose_cable_is_not_mistaken_for_blocked_pings`, `a_line_that_is_dead_from_the_start_is_an_outage` |
| A fault that moves is blamed on its new place, and recorded as two | all of `moving.rs` |
| An outage is recorded as long as it was, whatever came before and after it | all of `outages.rs` |
| The numbers are those of the fault | `a_fault_is_said_to_be_as_large_as_it_is`, `a_long_evening_is_as_bad_as_it_was_on_average` |
| The window does not blink, and a fault that comes and goes is one incident | all of `returning.rs` |
| Never conclude from a single packet | `a_single_lost_packet_never_leads_to_a_conclusion` |
| Show confidence, and "غير مؤكد" when evidence is weak | `confidence_grows_with_the_evidence`, `weak_evidence_is_called_uncertain` |
| Sleep and shutdown are "no data", never an outage | all of `gaps.rs` |
| Normal mode: every target once per second, DNS every 30 s | `normal_mode_probes_every_target_once_per_second`, `dns_is_checked_every_thirty_seconds` |
| Match mode: 4 per second near, 2 per second far | `match_mode_probes_the_near_path_four_times_and_the_internet_twice` |
| In parallel | `waiting_for_one_target_does_not_hold_up_the_others` |
| Raw data for 7 days, minute summaries for a year | `raw_data_lives_seven_days_and_summaries_one_year` |

## How often it is right

`calibration.rs` runs 144 random faults of each kind in each mode and counts how often the right
place was named, how often the place was left open, and how often a wrong one was named.

| Fault | Right, normal mode | Right, match mode |
|---|---|---|
| Cut for 1 s | 33% | 83% |
| Cut for 2 s | 33% | 100% |
| Cut for 5 or 30 s | 100% | 100% |
| 40 or 100 ms slower | 100% | 100% |
| 30% loss for 1 min | 99% | 100% |
| 10% loss for 2 min | 99% | 99% |
| 5% loss for 3 min | 86% | 99% |
| 2% loss for 10 min | 74% | 97% |

The rest was left open or not noticed at all, but almost never put in a wrong place. One ping per
second is too few to place a cut of a second or two, so only match mode can do that. "High
confidence" named a wrong place in 4 of about 1,050 incidents in normal mode and in 1 of about
1,380 in match mode. The test fails if that share ever exceeds 1%. Four simulated days on a healthy
line with a stray loss in every thousand packets raise no alarm.

An outage of a minute is recorded as 59 to 62 seconds on average, whether the line was fine around
it, slow, or losing up to 80% of the packets. The worst single result was 10 seconds off.

A weak line takes time to notice. In normal mode, the window speaks of 30% loss after 6 seconds on
average and of 10% after 12, in match mode after 3 and 7. A cut takes 3 seconds at most.

After a minute in normal mode, 30% loss is shown as 31% on average, give or take 4, and a delay of
90 ms as 90 ms, give or take 2. A weak trickle looks worse at first, because it is noticed when it
happens to be at its worst: 5% loss is shown as 9% after 20 seconds and as 6% after two minutes.

These are results on a simulated network. A real line can behave in ways the simulation does not
know.

## What it cannot know

- How fast a line usually is, while the app is new on it. It takes the reply times of the first
  minutes for usual. A line that is slow at that time does not look slow until it has been faster.
- An intermediate router that only passes traffic through, like a switch, does not show up on the
  route. A fault there looks exactly like a fault in the cable.
- Other devices at home can fill the line. That looks similar to a weak cable, but it usually makes
  replies slower before it loses them. The app says which of the two it resembles.
- Pings show that a packet or its answer was lost, not on which of the two ways.
