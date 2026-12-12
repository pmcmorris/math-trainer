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

Answer digits are typed one at a time, in the op's typing order; a wrong key is shown briefly in red and lowers the gold the question earns.
So that pressing every key until one is right earns nothing, a question allows `floor(digits × 1.5) + 1` wrong keys: 2 for a one-digit answer, 4 for two digits, 5 for three.
The next wrong key fails the question: the card turns red, the correct answer fills the boxes in green, no keys are taken, and after 2 seconds the next question is asked.
A failed question earns no gold and no practice time, and is recorded as an answer with a mistake, so the fact still counts against the student; for speed it counts as the slowest an answer can be.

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
gold = floor(accuracy × speed × heat × difficulty × value)
value = 1000 × pace in minutes
pace after an answer = (60 × pace before it + the answer's practice time) / 61
starting pace = the practice time that 0.5 + 25 × digits pays for
```

- Value: adapts to the student, so answering at their own pace earns 1000 gold per minute of practice before the other factors.
  It is the gold 1000 per minute pays for the student's pace in the exercise: a rolling average of the practice time of their answers to it, failed questions left out.
  Practice time is an answer's time, up to its limit, plus the time its answer is shown.
  Each answer is valued by the pace before it, then moves the pace with a weight of 1 against the pace's 60, so the pace follows the student's recent answers without keeping them; only the pace is stored.
  A student new to an exercise starts at the pace that `0.5 + 25 × digits` gold pays for, 1.53 seconds for a one-digit answer, so their first answers are worth that and the value moves toward their own pace as they practice.
  The guest's answers keep the starting value.
- Accuracy: 1 with no wrong keys, 0.8 with fewer wrong keys than the answer has digits, and 0 otherwise.
- Speed, by the time for each digit of the answer: 0.8 over 3 seconds, and 1 otherwise. There is no bonus for answering faster, since the value already follows the student's pace.
- Heat: see below.
- Difficulty: 1 for now. Later, exercises will be rated for difficulty against the student's level, and harder ones will earn more.

For example, a student whose pace in an exercise is 1.4 seconds of practice an answer has answers worth `1000 × 1.4 / 60` = 23.3, so an answer typed cleanly earns `floor(1 × 1 × 1 × 1 × 23.3)` = 23 gold.

Earning gold plays a short sound of coins.
A student's gold balance is all the gold they have earned, plus any awarded to them, less what they have spent in the store, carried forward from day to day.
Gold is awarded by hand with the `award-gold` command, such as a bonus from a parent or teacher, and is kept with an optional note of why; awards add to the balance but are not counted as gold earned in the practice statistics.
It is shown in the nav bar just left of their name; during an exercise it rises as gold is earned.
Guest practice is not recorded, so the guest has no balance.

The value makes a student earn about 1000 gold per minute of practice whatever their pace or the length of the answers; accuracy, slow answers and heat then move it from there.
A focused student working hard will earn more.
A distracted student will earn less.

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
Mastery is judged against fixed goals, not against the student's own average, so an exercise can be achieved.
The rules live in `code/math-trainer/src/mastery.rs`; the numbers below are its starting values and are meant to be tuned.

### Facts

A fact, such as 7 × 8, is judged for an exercise from its last 5 answers that count toward that exercise.
Addition and multiplication facts are the same either way round, so 8 × 7 counts toward 7 × 8.

Answers count toward an exercise when they are given in that exercise, or in a broader exercise that asks every fact the exercise does.
Recalling 7 × 8 among the times 7 facts says little about recalling it among all the times tables, so each mixed exercise is tracked on its own:

- practice in Times 7 counts toward neither Random multiplication nor Times 8;
- practice in Random multiplication counts toward Times 7, Times 8 and every other times table, since recalling a fact in a mix is at least as hard.

```mermaid
flowchart LR
    random["Multiplication: random"] --> t7["Times 7"]
    random --> t8["Times 8"]
    mixed["Random (addition and subtraction)"] --> add["Addition: single digits"]
    mixed --> sub["Subtraction: single digits"]
```

An arrow shows whose answers count toward which exercise.

- Not started: never answered.
- Learning: fewer than 3 answers, or more than 1 mistake among them.
- Accurate: at least 3 answers with at most 1 mistake.
- Fluent at a speed: accurate, with a median time per digit within that speed's limit.

### Speeds

| Speed | Time per digit |
|:------|:---------------|
| Bronze | 2.0 s |
| Silver | 1.5 s |
| Gold | 1.0 s |
| Platinum | 0.75 s |

### Exercises

An exercise reaches a level once 90% of its facts have.

Exercises with more than 60 facts, such as two-digit addition and the random exercises, cannot have every fact answered several times.
They are judged instead from a sample: the newest answer to each of the 50 facts answered most recently, needing at least 30 facts, and reaching a level once 80% of the sampled answers have.
Taking one answer per fact means a sample shows breadth, so answering one times table well within random multiplication does not master it.

An exercise that is accurate or better but has not been practiced for 21 days is due for review.
It keeps its level, shown faded, so review is a reminder rather than a loss.

### Speed Goal

Each student has a speed goal that gets faster as they get older and more advanced.

- The starting goal comes from the student's age, worked out from their birth year and month: Bronze under 8, Silver from 8, Gold from 10, and Bronze when the age is not known.
- Once the student has practiced at least 3 exercises and 75% of the exercises they have practiced reach the goal, the goal moves up to the next speed. Platinum is reached only this way.
- Only exercises the student has practiced count, since practicing one exercise answers some facts of others.

### Skills and Exercises Pages

So that no page lists every exercise at once, which is too much to take in and too long for a small screen, exercises are chosen in two steps:

- The skills page, reached from the welcome page, has a button for each skill, such as Addition or Multiplication.
- Each skill's page lists only that skill's exercises, after a button for the one to practice next.

For a registered student:

- the skills page shows on each skill how many of its exercises are at the goal;
- a skill's page suggests the exercise to practice next, and shows the speed goal with a key to the marks on the exercises, and how many of its exercises are at the goal;
- on each exercise, a colored dot for the level reached, a bar of how close the exercise is to the goal, a check mark once it is there, and a review mark when it is due.

Guest practice is not recorded, so the guest sees the skills and exercises without progress.

When an exercise is complete, its page leads back to its skill's page.

### Practice Next

Each skill's page suggests one of the skill's exercises to practice next, choosing the first of these that applies:

- Weak facts: the exercise that best practices the facts the student has been slowest at or missed most in the last 14 days, compared with their own average. Each weak fact counts toward the most specific of the skill's exercises that ask it, so a weak 7 × 8 leads to Times 7 or Times 8 rather than Random multiplication, and the Mixed skill still leads to its own exercise.
- Review: the first exercise listed that is due for review.
- Next on the list: the first exercise listed that is not yet at the speed goal.

Once every exercise of the skill is at the goal and none is due for review, nothing is suggested.
Guest practice is not recorded, so the guest gets no suggestion.

### After an Exercise

When a recorded exercise is complete, its summary lists the facts to work on: those answered with a mistake, or slower on average than the student's speed goal.
They are grouped under the most specific exercises that practice them, at most 3, each exercise chosen to practice the most facts not yet grouped.
After a mixed exercise, this sends a student who stumbles on 7 × 8 and 6 × 7 to Times 7; after a focused exercise, it sends them back to the same exercise.

### Planned

- A suggested path through the exercises, such as times 2, 5 and 10 before times 6 to 9, and divide by n after times n, used for recommendations without locking exercises.
- A suggested path for Practice Next to follow, in place of the order exercises are listed in.
- A fact map on the welcome page, a times table and addition grid colored by each fact's level.
- More progress after an exercise: a level reached, or how many facts are left to the next level.
