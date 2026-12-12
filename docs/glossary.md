# Glossary

Any project specific terms should be clarified here.

| Term | Name / Alias | Description |
|:-----|:-------------|:------------|
| Student | | Registered users who practice math on the site |
| Guest | | A student selection for practicing without a registered student; identified by the student id `guest` |
| Skill | | An area of arithmetic, such as addition or multiplication, that groups the exercises practicing it; the skills page lists them |
| Exercise | | Practice of one specific skill, such as the times 7 table, to build speed and accuracy; it teaches nothing new. Each asks a set number of questions |
| Lesson | | Teaches something new, such as a method or a concept; separate from exercises and tests. Not built yet |
| Test | | Measures a student's proficiency in an area rather than building a skill up, though taking tests is still good practice; separate from exercises and lessons. Not built yet |
| Fact | | A single step of arithmetic a student recalls, such as 3 + 2 or 7 × 8, tracked whichever exercise asks it; for addition and multiplication, 8 × 7 is the same fact. Each column of an addition or subtraction tests a fact of its own, with carrying or borrowing as separate facts; see [Facts](design.md#facts) |
| Level | | How well an exercise is known: not started, learning, accurate, or fluent at a speed; see [Progress and Mastery](design.md#progress-and-mastery) |
| Speed | Bronze, Silver, Gold, Platinum | A limit on the time per digit of an answer, which an exercise's facts or answers are answered within for it to be fluent at that speed |
| Speed goal | Goal | The speed a student is working toward, set by their age and raised as they advance |
| Review due | Time to review | An exercise that is accurate or better but has not been practiced for weeks |
| Gold | Balance | What an answered question earns, about 1000 a minute of practice at the student's own recent pace, more for an exercise that is a challenge for them, and less for wrong keys; a student's balance is what they have earned, plus any gold awarded to them by hand or for reaching levels, less what they have spent in the store, and carries forward from day to day. Not to be confused with the Gold speed; see [Gold](design.md#gold) |
| Challenge | Gold rate | How much an exercise pays a student, as a multiplier of gold, from the best level they have reached in it against their speed goal: more for exercises they are still learning, less for those they have mastered; see [Challenge](design.md#challenge) |
| Heat | Flame | A multiplier on the gold a student earns, starting at 1 each day and raised by events such as 12 minutes of practice; shown as a flame once above 1. See [Heat](design.md#heat) |
| Store | | Where students spend gold on rewards, such as screen time; see [Store](design.md#store) |
| Purchase | Ledger | An item a student bought in the store; their purchase ledger records each one with its date, name and cost |
| Number pad | Pad | Buttons for typing answer digits by touch or with a mouse, below the question where there is room and otherwise beside it, on the side of the student's writing hand; see [Number Pad](design.md#number-pad) |
| Hand | Handedness | The hand a student writes with, left or right; a preference that puts the number pad on that side |
| Failed question | Missed | A question that took more wrong keys than it allows; it earns no gold or practice time, and its correct answer is shown in green on a red card |
