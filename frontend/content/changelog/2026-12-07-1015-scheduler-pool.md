The scheduler holds at least 13 database connections, one for each task due in the same minute and two more, so a scheduled task no longer fails waiting for a connection when many fall due together.
