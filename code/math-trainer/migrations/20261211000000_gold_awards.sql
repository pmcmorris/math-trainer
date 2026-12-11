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
