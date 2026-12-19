-- Initial schema: students, their practice sessions, every answer, the facts it tested
-- and the wrong keys they produce, gold awarded to them, and what they buy in the store.
-- Statistics such as accuracy, speed, practice time and gold balance are derived from
-- these rows rather than stored; only each student's pace in each exercise, a rolling
-- average, the exercises whose goal they have reached, and their bonuses are kept.
--
-- Conventions:
-- - Times are INTEGER Unix milliseconds (UTC).
-- - Exercises are defined in code, so they are referenced by slug, not by foreign key.
-- - Ops use the same ASCII values as the `Op` serde names: + - * /

-- Registered students. The guest is not stored; guest practice is not recorded.
CREATE TABLE students (
    -- Stable id used in the student cookie, such as `erin`.
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    -- The month a student was born, which sets the speed goal they start with. Both are
    -- empty when the birth month is not known.
    birth_year INTEGER CHECK (birth_year BETWEEN 1900 AND 9999),
    birth_month INTEGER CHECK (birth_month BETWEEN 1 AND 12),
    -- The hand a student writes with. When the number pad goes beside the question,
    -- on short landscape screens, it goes on that side.
    hand TEXT NOT NULL DEFAULT 'right' CHECK (hand IN ('left', 'right'))
) STRICT;

-- One visit to an exercise page, from loading it until the last answer given on it.
CREATE TABLE practice_sessions (
    id INTEGER PRIMARY KEY,
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    exercise_slug TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    -- Moved forward with every answer.
    ended_at INTEGER NOT NULL,
    -- Milliseconds of practice, added to with every answer: the time spent on the
    -- question, up to a limit per question, so idle time is not counted.
    practice_ms INTEGER NOT NULL DEFAULT 0 CHECK (practice_ms >= 0),
    -- Whether the exercise was at its accuracy goal when the session started, which
    -- lowers the rate all its answers pay at, even after the session itself reaches it.
    at_goal INTEGER NOT NULL DEFAULT 0 CHECK (at_goal IN (0, 1)),
    CHECK (ended_at >= started_at)
) STRICT;

CREATE INDEX practice_sessions_student_started
    ON practice_sessions (student_id, started_at);

-- A question answered in full, recorded when its last digit is typed, or failed by
-- pressing more wrong keys than it allows.
CREATE TABLE answers (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES practice_sessions (id) ON DELETE CASCADE,
    -- Number of the question within the session, counting from 1.
    question_number INTEGER NOT NULL CHECK (question_number >= 1),
    op TEXT NOT NULL CHECK (op IN ('+', '-', '*', '/')),
    x INTEGER NOT NULL,
    y INTEGER NOT NULL,
    -- The correct answer; for a failed question, shown to the student but not typed.
    answer INTEGER NOT NULL,
    -- Milliseconds from the question appearing to its last digit, or to the key that
    -- failed it, measured by the browser.
    elapsed_ms REAL NOT NULL CHECK (elapsed_ms >= 0),
    -- Whether any wrong key was pressed for this question.
    mistake INTEGER NOT NULL CHECK (mistake IN (0, 1)),
    -- Whether the question was failed. A failed question has a mistake, no gold and no
    -- practice time, so the facts a student fails still count against them.
    failed INTEGER NOT NULL DEFAULT 0 CHECK (failed IN (0, 1)),
    -- Gold earned by the answer. A student's gold balance is the gold earned over all
    -- their answers, carried forward from day to day.
    gold INTEGER NOT NULL CHECK (gold >= 0),
    answered_at INTEGER NOT NULL,
    UNIQUE (session_id, question_number)
) STRICT;

-- Supports per-fact statistics, such as speed and accuracy on 7 × 8.
CREATE INDEX answers_fact ON answers (op, x, y);

-- The facts each answer tested, such as 3 + 2 or 7 × 8, so a student's facts are tracked
-- whichever exercise asks them. A column of an addition or subtraction tests its own fact
-- through its digit of the answer, ones first, such as 6 + 5 then 2 + 1 with 1 carried
-- for 15 + 26; a multiplication or division in the 12 × 12 table tests one fact through
-- the whole answer.
CREATE TABLE answer_facts (
    answer_id INTEGER NOT NULL REFERENCES answers (id) ON DELETE CASCADE,
    -- The fact's place among the answer's facts, counting from 0: its column, ones first,
    -- for column arithmetic.
    position INTEGER NOT NULL CHECK (position >= 0),
    -- The fact's name, such as `add_3_2`, `add_carry_one_3_2` or `multiply_12_7`, with the
    -- larger number first where order does not change the answer.
    fact TEXT NOT NULL,
    -- Whether a wrong key was pressed on a digit that shows the fact. Several wrong keys on
    -- a fact's digits count as one mistake.
    mistake INTEGER NOT NULL CHECK (mistake IN (0, 1)),
    PRIMARY KEY (answer_id, position)
) STRICT;

-- A wrong printable key pressed while answering a question. Kept separately from
-- answers because it can happen several times per question, and because questions
-- that are abandoned before completion still have wrong keys worth knowing about.
CREATE TABLE wrong_keys (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES practice_sessions (id) ON DELETE CASCADE,
    question_number INTEGER NOT NULL CHECK (question_number >= 1),
    op TEXT NOT NULL CHECK (op IN ('+', '-', '*', '/')),
    x INTEGER NOT NULL,
    y INTEGER NOT NULL,
    -- The correct digits typed before the wrong key, in typing order.
    typed TEXT NOT NULL,
    -- The key that was pressed instead of the expected digit.
    key TEXT NOT NULL,
    elapsed_ms REAL NOT NULL CHECK (elapsed_ms >= 0),
    pressed_at INTEGER NOT NULL
) STRICT;

CREATE INDEX wrong_keys_session_question ON wrong_keys (session_id, question_number);

-- The purchase ledger: one item a student bought in the store with their gold. A
-- student's gold balance is the gold earned over all their answers, plus gold awarded to
-- them, less the gold spent here. Items are defined in code, so each is referenced by slug; its name and price are
-- kept as they were when bought, as a receipt.
CREATE TABLE purchases (
    id INTEGER PRIMARY KEY,
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    item_slug TEXT NOT NULL,
    item_name TEXT NOT NULL,
    -- Gold spent on the item.
    price INTEGER NOT NULL CHECK (price > 0),
    purchased_at INTEGER NOT NULL
) STRICT;

CREATE INDEX purchases_student_purchased ON purchases (student_id, purchased_at);

-- Gold awarded to a student by hand, such as a bonus from a parent or teacher, rather
-- than earned by answering questions. It adds to the student's gold balance.
CREATE TABLE gold_awards (
    id INTEGER PRIMARY KEY,
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    gold INTEGER NOT NULL CHECK (gold > 0),
    -- Why the gold was awarded, if given.
    note TEXT,
    awarded_at INTEGER NOT NULL
) STRICT;

CREATE INDEX gold_awards_student ON gold_awards (student_id);

-- A student's pace in an exercise: a rolling average of the practice time, in
-- milliseconds, of their answers to it, failed questions left out, over the number of
-- answers it averages, up to 10. Each answer moves it toward that answer's practice time.
-- It sets what their next answer is worth, so that they earn the same gold for each
-- minute of practice whatever their pace.
CREATE TABLE answer_paces (
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    exercise_slug TEXT NOT NULL,
    practice_ms REAL NOT NULL CHECK (practice_ms > 0),
    answers INTEGER NOT NULL CHECK (answers > 0),
    PRIMARY KEY (student_id, exercise_slug)
) STRICT;

-- The exercises whose accuracy goal a student has reached, one row for each, kept even if
-- the exercise later slips back, since progress is worked out from recent answers.
-- Reaching an exercise's goal the first time awards gold, which adds to the student's
-- gold balance.
CREATE TABLE goals_reached (
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    exercise_slug TEXT NOT NULL,
    gold INTEGER NOT NULL CHECK (gold >= 0),
    reached_at INTEGER NOT NULL,
    PRIMARY KEY (student_id, exercise_slug)
) STRICT;

-- The skills a student has completed, by having every exercise of the skill at its goal at
-- once, one row for each, kept even if an exercise later slips back. Completing a skill the
-- first time awards gold, which adds to the student's gold balance.
CREATE TABLE skills_completed (
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    skill_slug TEXT NOT NULL,
    gold INTEGER NOT NULL CHECK (gold >= 0),
    completed_at INTEGER NOT NULL,
    PRIMARY KEY (student_id, skill_slug)
) STRICT;

-- A bonus the coach has given a student on an exercise, which lasts only the day it is
-- given, in the server's time zone. Completing the exercise uses up the lowest bonus
-- waiting on it, paying gold for it, which adds to the student's gold balance.
CREATE TABLE bonuses (
    id INTEGER PRIMARY KEY,
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    exercise_slug TEXT NOT NULL,
    -- What the bonus multiplies the gold earned in the exercise by, such as 1.5.
    factor REAL NOT NULL CHECK (factor > 1),
    given_at INTEGER NOT NULL,
    -- The session that used the bonus up, and the gold it paid; both empty while it waits.
    session_id INTEGER REFERENCES practice_sessions (id) ON DELETE SET NULL,
    used_at INTEGER,
    gold INTEGER CHECK (gold >= 0),
    CHECK ((used_at IS NULL) = (gold IS NULL))
) STRICT;

CREATE INDEX bonuses_student_exercise ON bonuses (student_id, exercise_slug);

-- The days the coach has given a student their bonuses, in the server's time zone, so it
-- gives them once a day.
CREATE TABLE coach_days (
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    -- The day, as YYYY-MM-DD.
    day TEXT NOT NULL,
    PRIMARY KEY (student_id, day)
) STRICT;

-- When the coach last cleared a student's progress on a fact in the exercises that are not
-- random: their answers to the fact before then no longer count there, toward progress or
-- toward which questions are asked. Answers are kept, so statistics are unchanged.
CREATE TABLE fact_clears (
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    fact TEXT NOT NULL,
    cleared_at INTEGER NOT NULL,
    PRIMARY KEY (student_id, fact)
) STRICT;

-- When the coach last cleared a student's progress on a random exercise, which it does
-- once the exercise reaches its goal: their answers before then no longer count there.
CREATE TABLE exercise_clears (
    student_id TEXT NOT NULL REFERENCES students (id) ON DELETE CASCADE,
    exercise_slug TEXT NOT NULL,
    cleared_at INTEGER NOT NULL,
    PRIMARY KEY (student_id, exercise_slug)
) STRICT;
