-- The month a student was born, which sets the speed goal they start with. Both are
-- left empty for students added before it was recorded, or whose birth month is unknown.
ALTER TABLE students ADD COLUMN birth_year INTEGER CHECK (birth_year BETWEEN 1900 AND 9999);
ALTER TABLE students ADD COLUMN birth_month INTEGER CHECK (birth_month BETWEEN 1 AND 12);
