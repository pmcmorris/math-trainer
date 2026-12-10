# Design

This document provides the high-level design of the application

## Overview

TODO

## Answering Questions

A lesson asks 20 questions, and is complete once the last is answered or failed; a bar under the question shows how many are done.
Practice time is still recorded for statistics, but does not decide when a lesson ends.

Answer digits are typed one at a time, in the op's typing order; a wrong key is shown briefly in red and costs the question its points.
So that pressing every key until one is right earns nothing, a question allows `floor(digits × 1.5) + 1` wrong keys: 2 for a one-digit answer, 4 for two digits, 5 for three.
The next wrong key fails the question: the card turns red, the correct answer fills the boxes in green, no keys are taken, and after 2 seconds the next question is asked.
A failed question earns no points and no practice time, and is recorded as an answer with a mistake, so the fact still counts against the student; for speed it counts as the slowest an answer can be.

## Progress and Mastery

Students need to see which lessons they have mastered, which need more work, and what to practice next.
Mastery is judged against fixed goals, not against the student's own average, so a lesson can be achieved.
The rules live in `code/math-trainer/src/mastery.rs`; the numbers below are its starting values and are meant to be tuned.

### Facts

A fact, such as 7 × 8, is judged for a lesson from its last 5 answers that count toward that lesson.
Addition and multiplication facts are the same either way round, so 8 × 7 counts toward 7 × 8.

Answers count toward a lesson when they are given in that lesson, or in a broader lesson that asks every fact the lesson does.
Recalling 7 × 8 among the times 7 facts says little about recalling it among all the times tables, so each mixed lesson is tracked on its own:

- practice in Times 7 counts toward neither Random multiplication nor Times 8;
- practice in Random multiplication counts toward Times 7, Times 8 and every other times table, since recalling a fact in a mix is at least as hard.

```mermaid
flowchart LR
    random["Multiplication: random"] --> t7["Times 7"]
    random --> t8["Times 8"]
    mixed["Random (addition and subtraction)"] --> add["Addition: single digits"]
    mixed --> sub["Subtraction: single digits"]
```

An arrow shows whose answers count toward which lesson.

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

### Lessons

A lesson reaches a level once 90% of its facts have.

Lessons with more than 60 facts, such as two-digit addition and the random lessons, cannot have every fact answered several times.
They are judged instead from a sample: the newest answer to each of the 50 facts answered most recently, needing at least 30 facts, and reaching a level once 80% of the sampled answers have.
Taking one answer per fact means a sample shows breadth, so answering one times table well within random multiplication does not master it.

A lesson that is accurate or better but has not been practiced for 21 days is due for review.
It keeps its level, shown faded, so review is a reminder rather than a loss.

### Speed Goal

Each student has a speed goal that gets faster as they get older and more advanced.

- The starting goal comes from the student's age, worked out from their birth year and month: Bronze under 8, Silver from 8, Gold from 10, and Bronze when the age is not known.
- Once the student has practiced at least 3 lessons and 75% of the lessons they have practiced reach the goal, the goal moves up to the next speed. Platinum is reached only this way.
- Only lessons the student has practiced count, since practicing one lesson answers some facts of others.

### Lessons Page

For a registered student, the lessons page shows:

- the speed goal, with a key to the marks on the lessons;
- for each section, how many of its lessons are at the goal;
- on each lesson, a colored dot for the level reached, a bar of how close the lesson is to the goal, a check mark once it is there, and a review mark when it is due.

Guest practice is not recorded, so the guest sees the lessons without progress.

### After a Lesson

When a recorded lesson is complete, its summary lists the facts to work on: those answered with a mistake, or slower on average than the student's speed goal.
They are grouped under the most specific lessons that practice them, at most 3, each lesson chosen to practice the most facts not yet grouped.
After a mixed lesson, this sends a student who stumbles on 7 × 8 and 6 × 7 to Times 7; after a focused lesson, it sends them back to the same lesson.

### Planned

- A suggested path through the lessons, such as times 2, 5 and 10 before times 6 to 9, and divide by n after times n, used for recommendations without locking lessons.
- Practice Next recommendations of three kinds: keep going on a lesson in progress, review a lesson that is due, and start the next lesson on the path.
- A fact map on the welcome page, a times table and addition grid colored by each fact's level.
- More progress after a lesson: a level reached, or how many facts are left to the next level.
