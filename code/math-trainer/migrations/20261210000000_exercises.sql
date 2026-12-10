-- What were called lessons are exercises: they practice a skill rather than teach one.
-- Lessons, which teach, and tests, which measure proficiency, are separate.
ALTER TABLE practice_sessions RENAME COLUMN lesson_slug TO exercise_slug;
