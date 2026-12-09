# Design

This document provides the high-level design of the application

## Overview

TODO

## Progress and Mastery

Students need to see which lessons they have mastered, which need more work, and what to practice next.
Mastery is judged against fixed goals, not against the student's own average, so a lesson can be achieved.
The rules live in `code/math-trainer/src/mastery.rs`; the numbers below are its starting values and are meant to be tuned.

### Facts

A fact, such as 7 × 8, is judged from its last 5 answers, from whichever lessons asked it.
Addition and multiplication facts are the same either way round, so 8 × 7 counts toward 7 × 8.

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
Because facts are shared, practicing Times 7 also moves Times 8 forward through 7 × 8.

Lessons with more than 60 facts, such as two-digit addition and the random lessons, cannot have every fact answered several times.
They are judged instead from a sample: the newest answer to each of the 50 facts answered most recently, needing at least 30 facts, and reaching a level once 80% of the sampled answers have.
Taking one answer per fact means a sample shows breadth, so mastering one times table does not master random multiplication.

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

### Planned

- A suggested path through the lessons, such as times 2, 5 and 10 before times 6 to 9, and divide by n after times n, used for recommendations without locking lessons.
- Practice Next recommendations of three kinds: keep going on a lesson in progress, review a lesson that is due, and start the next lesson on the path.
- A fact map on the welcome page, a times table and addition grid colored by each fact's level.
- Progress after a lesson: a level reached, or how many facts are left to the next level.
