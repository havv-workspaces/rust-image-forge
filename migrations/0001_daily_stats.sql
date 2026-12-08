-- Anonymous daily counters per format pair. Nothing else is stored: no IP, user agent,
-- file name or size. Rows older than 7 days are deleted by the daily cron trigger.
CREATE TABLE daily_stats (day TEXT NOT NULL, src TEXT NOT NULL, dst TEXT NOT NULL, ok INTEGER NOT NULL DEFAULT 0, failed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (day, src, dst)) WITHOUT ROWID;
