-- Questions failed by pressing more wrong keys than a question allows. A failed question
-- is recorded as an answer with a mistake, no points and no practice time, so the facts
-- a student fails still count against them. Its answer is the correct answer, shown to
-- the student but not typed, and its elapsed time runs to the key that failed it.
ALTER TABLE answers ADD COLUMN failed INTEGER NOT NULL DEFAULT 0 CHECK (failed IN (0, 1));
