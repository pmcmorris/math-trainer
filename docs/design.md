# Design

This document provides the high-level design of the application

## Overview

Students work through three kinds of activity, each with its own purpose:

- Exercises practice one specific skill, such as the times 7 table, building speed and accuracy. They teach nothing new.
- Lessons teach something new, such as a method or a concept. They are planned but not built yet.
- Tests measure a student's proficiency in an area rather than build a skill up, though taking them is still good practice. They are planned but not built yet.

Each is kept separate, since they differ in how they are presented, recorded and judged.

## Nav Bar

A bar across the top of every page shows where the student is, as breadcrumbs from the home page, then the gold earned in an exercise, then the student's heat, gold balance and name.
It stays on one line: the home page is a house, and the current page's name is cut short with an ellipsis when it is long, showing in full on hover.

On narrow screens, such as phones, the bar is compact:

- The levels between the home page and the current page fold into a `…` button, which opens a menu of them.
- An exercise shows only the total gold it has earned, without what the last answer added.
- During an exercise, the gold balance is left out; other pages still show it.

## Answering Questions

An exercise asks 20 questions, and is complete once the last is answered or failed; a bar under the question shows how many are done.
Practice time is still recorded for statistics, but does not decide when an exercise ends.

A question is written vertically, like a sum on paper, with the digits lined up in columns under a bar.
Questions that test a single fact, in single-digit addition and subtraction, the times tables and division, are instead written on one row half the time, at random, such as `7 × 8 = 56`, so students learn to read both.
Questions worked in columns are always written vertically.
A question on one row is typed as it reads, left to right, so only questions whose answers are typed that way already, or have one digit, may be written on one row.
The question keeps one size through an exercise, as tall as a question written vertically and as wide as the widest of the exercise's questions either way, so the card and the number pad beside or below it never move from one question to the next.
On narrow screens held upright the question is smaller, so the widest, such as `108 ÷ 12 = 9` on one row, still fits.

Answer digits are typed one at a time, in the op's typing order; a wrong key is shown briefly in red and lowers the gold the question earns.
So that pressing every key until one is right earns nothing, a question allows `floor(digits × 1.5) + 1` wrong keys: 2 for a one-digit answer, 4 for two digits, 5 for three.
The next wrong key fails the question: the card turns red, the correct answer fills the boxes in green, no keys are taken, and after 2 seconds the next question is asked.
A failed question earns no gold and no practice time, and is recorded as an answer with a mistake, so the facts it got to still count against the student; for speed it counts as the slowest an answer can be.

### Choosing Questions

Each question is made from the facts it tests (see [Facts](#facts)), chosen first, rather than from random numbers.
The rules live in `code/math-trainer/src/facts.rs`, and the numbers below are meant to be tuned.

- A question that tests one fact, such as 3 + 2 or 7 × 8, chooses the fact from those the exercise asks, then which way round to ask it, 3 + 2 or 2 + 3, with equal chance.
- A question worked in columns, such as 47 + 5, chooses the fact for each column from right to left, from those the column can have given the carry from the column before, then which digit goes on top.
  The exercise can still limit the facts, such as allowing no carrying or carrying at most once, and an answer never has more digits than the exercise allows.
- Facts are chosen by weight, from the student's last 5 answers that tested each, in any exercise.
  A fact starts at 1, gains 36 times the share of the accuracy goal of 80% it lacks (see [Facts](#facts)), and gains 0.25 for each day since it was last answered, up to 2.
  So a fact never answered (37) is far likelier than one at the goal (1), and one with recent mistakes or few answers is asked again soon: 14.5 after one right answer, 7 after two, 3.25 after three, and 10 with 2 mistakes in 5.
  A fact at the goal, with 4 right answers or 1 mistake in its last 5, is as unlikely as one answered right 5 times, so questions go to the facts progress still needs.
- The same question is never asked twice in a row.
  Asking a fact either way round means two questions in a row rarely share an answer without being kept apart on purpose.
- The guest's practice is not recorded, so every fact is new to them and is chosen with equal chance.

With the starting values, a student who makes few mistakes leaves Learning in Addition: single digits, no carrying, which has 30 facts, after about 95 questions; 81 is the least it could take.

### Number Pad

A number pad beside the question lets students answer without a keyboard, by touch or with a mouse.
It is laid out like a keyboard's number pad: 7, 8 and 9 on top, and along the bottom 0, two columns wide, and a decimal point, which is disabled unless the exercise uses decimals; none do yet.
A digit tapped on the pad is the same as the digit typed on a keyboard, and is sent as soon as the button is pressed rather than when it is released, so answers by touch or mouse are timed as fairly as typed ones.
A pressed button lights up for a tenth of a second, so each tap is seen without the last digit staying lit for the next question.
The pad goes below the question wherever there is room, so it stays put as questions change.
On landscape screens too short for both, such as a phone on its side, it goes beside the question, on the side of the hand the student writes with, so left-handed students have it on the left.
Students write with their right hand unless set otherwise; for now the hand is set with the `set-hand` command, until there is a preferences page for students to change it themselves.

## Gold

Each question answered earns gold; a failed question earns none.
The rules live in `code/math-trainer/src/gold.rs`, and the numbers below are meant to be tuned.

```
gold = floor(accuracy × heat × rate × value)
value = 1000 × pace in minutes
pace after an answer = (n × pace before it + the answer's practice time) / (n + 1)
  where n = answers the pace averages so far, up to 9
first pace = the first answer's own practice time
```

- Value: adapts to the student, so answering at their own pace earns 1000 gold per minute of practice before the other factors.
  It is the gold 1000 per minute pays for the student's pace in the exercise: a rolling average of the practice time of their answers to it, failed questions left out.
  Practice time is an answer's time, up to its limit, plus the time its answer is shown.
  Each answer is valued by the pace before it, then moves the pace: until the student has 10 answers in the exercise the pace is the plain average of all of them, and after that each answer replaces a tenth of it, so the pace follows about the last 10 answers without keeping them; only the pace and how many answers it averages are stored.
  A student new to an exercise has no pace, so their first answer is paced by its own practice time and earns the full rate for it, whatever its length.
  The guest's answers are not recorded, so each is paced by itself.
- Accuracy: 1 with no wrong keys, 0.8 with fewer wrong keys than the answer has digits (0.9 in an exercise with a bonus waiting, since the coach sends students to exercises they find hard), and 0 otherwise.
- Heat: see below.
- Rate: 0.5 in an exercise already at its accuracy goal (see [Exercises](#exercises)), and 1 otherwise, so students may still practice an exercise they have achieved, but earn more on those they have not.
  It is judged as each exercise starts and holds to its end, so an exercise that reaches its goal is paid in full for all its answers, and the next one pays half; an exercise that slips back below its goal pays in full again from the next start.

For example, a student whose pace in an exercise is 1.4 seconds of practice an answer has answers worth `1000 × 1.4 / 60` = 23.3, so an answer typed cleanly earns `floor(1 × 1 × 1 × 23.3)` = 23 gold, or 11 once the exercise is at its goal.

Completing an exercise also pays for the bonuses waiting on it; see [Bonuses](#bonuses).

Earning gold plays a short sound of coins.
A student's gold balance is all the gold they have earned, plus any awarded to them by hand, for reaching goals or for bonuses, less what they have spent in the store, carried forward from day to day.
Gold is awarded by hand with the `award-gold` command, such as a bonus from a parent or teacher, and is kept with an optional note of why; awards add to the balance but are not counted as gold earned in the practice statistics.
It is shown in the nav bar just left of their name; during an exercise it rises as gold is earned.
Guest practice is not recorded, so the guest has no balance.

The value makes a student earn about 1000 gold per minute of practice whatever their pace or the length of the answers; accuracy, heat and rate then move it from there. How long a single answer takes does not change what it earns.
A focused student working hard will earn more.
A distracted student will earn less.

### Bonuses

Bonuses lead students to the exercises they most need.
Once a day, a coach gives each student bonuses on exercises; completing an exercise uses up one of them, which pays gold.
The coach lives in `code/math-trainer/src/coach.rs`.

- For now the coach gives two ×1.5 bonuses and two ×1.25 bonuses, the ×1.5 bonuses to the exercises furthest from their accuracy goal among those the student has practiced, then those they have not, and only then those already at their goal.
  A coach that runs daily and decides what each student should focus on will replace this.
- The coach gives a student their bonuses the first time their exercises are shown on a day, in the server's time zone, recorded in the `coach_days` table, and a simulated exercise does the same on its own day.
- Before giving bonuses, the coach clears progress, so students keep practicing what they find hard; bonuses then go to the exercises that need them after clearing.
  - For each op, addition, subtraction, multiplication and division, it clears the fact with the slowest time per digit and the fact with the most mistakes, as the skills pages judge them, in the exercises that are not random.
    It judges each fact only on answers since the fact was last cleared, over the last 14 days at most, so a fact just cleared needs 3 new answers before it can be picked again.
  - It clears every random exercise at its goal, so the goal of a random exercise can be worked toward over several days, and once reached is earned again.
  - Clearing does not delete answers, so statistics are unchanged; answers from before the clear no longer count toward the exercise's progress or toward which questions it asks, so a cleared fact is asked as often as one never answered.
    Clears are kept in the `fact_clears` and `exercise_clears` tables.
  - A goal reached before still awards its gold only once.
- Bonuses are kept in the `bonuses` table, and last only the day they are given, to reward practicing every day: those not used by the end of the day are gone.
- Answers pay their gold as they are answered, but a bonus pays only on completing the exercise, answering or failing its last question: a ×1.5 bonus pays `floor(gold earned in the exercise × 0.5)`.
  Leaving an exercise unfinished pays nothing for its bonus, so restarting an exercise to keep a bonus earns nothing from it.
- Only one bonus is active at a time: completing an exercise uses up the lowest bonus waiting on it, and any others wait for the next time it is completed that day.
- A bonus waiting on an exercise also eases the penalty for wrong keys; see Accuracy above.

Bonuses are shown wherever an exercise can be chosen and while it is practiced:

- On a skill's page, each exercise with a bonus waiting, and the one to practice next, has a bright gold pill with a coin and the active bonus's factor, such as ×1.25; hovering over it explains it.
- During an exercise, the nav bar shows the pill beside the gold earned, until completing the exercise uses the bonus up.
- On completing the exercise, the last award in the nav bar shows the bonus and its gold, the coins sound, and the gold is added to the balance; the summary shows it too.
- The guest's practice is not recorded, so the guest has no bonuses.

### Goal Award

The first time an answer brings an exercise to its accuracy goal (see [Exercises](#exercises)), it awards 1000 gold, once.
The random exercises, which mix a skill's facts at random (Multiplication: random, Division: random, and Random), award 2000 instead, since reaching their goal takes the whole skill.
The exercises whose goal a student has reached are kept in the `goals_reached` table, since progress is otherwise worked out from recent answers, so an exercise that slips back and reaches its goal again awards nothing more.
The goal may be reached by practicing its facts in another exercise; it is recorded once an answer in the exercise itself shows it.
The last award in the nav bar says the goal is reached, with its gold, and the summary of the completed exercise shows it too.

Completing a skill, with every one of its exercises at its goal at once, awards 500 gold more, once.
It is checked with every answer that leaves its exercise at its goal, whether or not that goal is new, since practicing one exercise can bring others of the skill to their goal.
Completed skills are kept in the `skills_completed` table, so a skill that slips back, such as when the coach clears progress, and is completed again awards nothing more.
The last award in the nav bar says the skill is complete, and the summary of the completed exercise shows it, such as "Addition complete! +500 gold".

Goal awards, skill awards and bonuses add to the balance but, like awards given by hand, are not counted as gold earned in the practice statistics.

### Store

Students spend their gold in the store, reached from the welcome page.
The guest has no gold, so is not offered the store.
The items for sale live in `code/math-trainer/src/store.rs`:

- Screen Time: 15 Minutes, for 15000 gold: 1000 gold a minute, so a minute of practice often earns about a minute of screen time.

Each item shows its price and a Buy button.
When the balance does not cover the price, the button is still shown but disabled, with how much more gold is needed.
Buying an item takes its price from the balance and records the purchase in the student's purchase ledger, with the item's name and price as they were when bought.
The store then confirms the purchase and plays the same sound of coins as earning gold.
The balance is checked as the purchase is recorded, so the same gold is never spent twice.

The welcome page lists the purchases made in each period, today, the last 7 days and the last 60 days, with their date, item and cost.
The list is left out of a period without purchases.

### Heat

Heat rewards steady practice by multiplying the gold a student earns.
It starts each day at 1, and events during the day add to it:

- 12 minutes of practice in a day adds 0.5.

Heat is worked out from the day's practice rather than stored, so it starts again at 1 each day without being reset.
Once it is above 1, a flame shows in the nav bar just left of the gold balance; during an exercise it appears as soon as the student earns it.
The guest's practice is not recorded, so the guest's heat is always 1.

## Progress and Mastery

Students need to see which exercises they have mastered, which need more work, and what to practice next.
Progress is measured against a fixed accuracy goal, not against the student's own average, so an exercise can be achieved.
The rules live in `code/math-trainer/src/mastery.rs`; the numbers below are its starting values and are meant to be tuned.

### Facts

A fact is a single step of arithmetic a student recalls, such as 3 + 2 = 5 or 7 × 8 = 56.
Facts are tracked for each student whichever exercise or test asks them, so a mistake on 3 + 6 in any exercise counts against the same fact.
Each answer records the facts it tested, with whether each had a mistake, in the `answer_facts` table.

- Addition and multiplication facts have the larger number first, since order does not change the answer: there is an `add_3_2` but no `add_2_3`.
- Addition and subtraction are worked in columns, ones first, and each column tests its own fact through its digit of the answer.
  Carrying makes a fact of its own: `add_carry_one_3_2` is 3 + 2 + 1 = 6, while `add_3_2` is 5.
  So 15 + 26 tests `add_6_5` in the ones column and `add_carry_one_2_1` in the tens column, and a carry out of the last column, as in 95 + 26, is written as `add_1_0`.
- Subtraction is the same: a column that borrows from the next is a fact with ten more on top, such as `subtract_13_7` for 3 − 7 in the ones column of 43 − 7, and a column borrowed from is `subtract_borrow_one_4_0`.
  A column whose digit would be a leading zero is not typed, so it tests nothing.
- Multiplication facts go up to 12 × 12, and division facts are their reverse, such as `divide_56_7`.
  A question in the 12 × 12 table tests one fact through its whole answer; one beyond it, such as 13 × 2, tests none.
- A wrong key counts against the fact of its digit: on the tens digit of 15 + 26, it counts against `add_carry_one_2_1` alone.
  In the 12 × 12 table every digit is the one fact, so a wrong key on any digit counts against it, and several wrong keys on one answer count as one mistake.
- A failed question tests only the facts up to the digit it was failed on.

A fact has two statistics, worked out from its last 5 answers, in any exercise:

- Accuracy: the share of them without a mistake, which can be worked out from any number of answers: while it has fewer than 5, one more answer is counted, as a mistake, so too little history counts against it.
  So no answers are 0% accurate, one right answer 50%, three right answers 75%, four 80%, and five 100%.
- Time per digit: the median of its answers' times per digit, mistakes included, so one slow answer does not set it.
  The time per digit of each fact's answers is that of the whole answer.

### Exercises

A student's goal in an exercise is an accuracy of 80% or better on every fact it covers, such as four right answers, or one mistake in five.
Progress toward the goal, from 0 to 1, sums each fact's accuracy, up to the goal, over the exercise's facts:

```
progress = Σ min(accuracy, 0.8) / (0.8 × facts)
```

So a fact past the goal does not make up for one short of it, and the exercise is at its goal only once every fact is.
Facts are shared, so practicing Times 7 also counts toward the 7 × 8 fact in Times 8 and Random multiplication.
An exercise worked in columns, such as two-digit addition, covers the facts of all its columns, carries and borrows included.

### Skills and Exercises Pages

So that no page lists every exercise at once, which is too much to take in and too long for a small screen, exercises are chosen in two steps:

- The skills page, reached from the welcome page, has a button for each skill, such as Addition or Multiplication.
- Each skill's page lists only that skill's exercises, after a button for the one to practice next.

For a registered student:

- the skills page shows on each skill how many of its exercises are at the goal;
- a skill's page suggests the exercise to practice next, says what fills the bars, with a key to the marks on the exercises, and shows how many of its exercises are at the goal;
- on each exercise, a bar of how close the exercise is to the goal, a check mark once it is there, and a pill for any bonuses waiting on it.

Guest practice is not recorded, so the guest sees the skills and exercises without progress.

When an exercise is complete, its page offers to practice it again, then, once it is at its goal, to go on to the next exercise not yet at its goal, then to go back to its skill's page.
The next exercise is the next of the same skill not at its goal, coming back round to the start of the skill, or else the next of the skills after it.
For a registered student, the buttons to exercises show the progress the exercise just made, as on the skill's page.

### Practice Next

Each skill's page suggests one of the skill's exercises to practice next, choosing the first of these that applies:

- Weak facts: the exercise that best practices the facts the student has been slowest at or missed most in the last 14 days, compared with their own average. Each weak fact counts toward the most specific of the skill's exercises that test it, those testing the fewest facts, so a weak 7 × 8 leads to Times 7 or Times 8 rather than Random multiplication, and the Mixed skill still leads to its own exercise.
- Next on the list: the first exercise listed that is not yet at its goal.

Once every exercise of the skill is at its goal, nothing is suggested.
Guest practice is not recorded, so the guest gets no suggestion.

### After an Exercise

When a recorded exercise is complete, its summary lists the facts to work on: those tested with a mistake, most mistakes first.
They are grouped under the most specific exercises that practice them, at most 3, each exercise chosen to practice the most facts not yet grouped.
After a mixed exercise, this sends a student who stumbles on 7 × 8 and 6 × 7 to Times 7.
Facts the exercise itself practices best, as after a focused exercise, are listed without a button of their own, pointing to Practice again, so no two buttons lead to the same place.

### Planned

- A suggested path through the exercises, such as times 2, 5 and 10 before times 6 to 9, and divide by n after times n, used for recommendations without locking exercises.
- A suggested path for Practice Next to follow, in place of the order exercises are listed in.
- A fact map on the welcome page, a times table and addition grid colored by each fact's accuracy and time per digit.
- More progress after an exercise, such as how many facts are left to the goal.
