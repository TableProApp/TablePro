-- Schema 5: team rows in sealed_floors, which pin a team as encrypted. No table changes, but a build before it asks
-- which build may read the file only when it finds a migration it does not have, so this one has to be here.
SELECT 1;
