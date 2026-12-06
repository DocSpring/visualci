Scheduled tasks no longer fail waiting for a database connection when several fall due in the same minute: the scheduler runs them one after another, with room for 6 connections.
