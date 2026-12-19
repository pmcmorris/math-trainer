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
| Goal | | An accuracy of 80% or better on every fact an exercise covers; see [Exercises](design.md#exercises) |
| Progress | Bar | How close an exercise is to its goal, from 0 to 1: each fact's accuracy, up to 80%, summed over the exercise's facts and divided by 80% of their number, counting only answers since the coach last cleared the fact, or for a random exercise the exercise |
| Gold | Balance | What an answered question earns, about 1000 a minute of practice at the student's own recent pace, less for wrong keys and half in an exercise already at its goal; a student's balance is what they have earned, plus any gold awarded to them by hand, for reaching goals, for completing skills or for bonuses, less what they have spent in the store, and carries forward from day to day. See [Gold](design.md#gold) |
| Bonus | Gold pill | A multiplier the coach gives a student on an exercise for the day, which completing the exercise uses up to pay gold, the lowest first; see [Bonuses](design.md#bonuses) |
| Coach | | What, once a day, clears each student's progress on their weakest facts and on random exercises at their goal, then gives them bonuses on the exercises they most need; see [Bonuses](design.md#bonuses) |
| Heat | Flame | A multiplier on the gold a student earns, starting at 1 each day and raised by events such as 12 minutes of practice; shown as a flame once above 1. See [Heat](design.md#heat) |
| Store | | Where students spend gold on rewards, such as screen time; see [Store](design.md#store) |
| Purchase | Ledger | An item a student bought in the store; their purchase ledger records each one with its date, name and cost |
| Number pad | Pad | Buttons for typing answer digits by touch or with a mouse, below the question where there is room and otherwise beside it, on the side of the student's writing hand; see [Number Pad](design.md#number-pad) |
| Hand | Handedness | The hand a student writes with, left or right; a preference that puts the number pad on that side |
| Failed question | Missed | A question that took more wrong keys than it allows; it earns no gold or practice time, and its correct answer is shown in green on a red card |
