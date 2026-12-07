A comparison that can't read from storage (the store failing for a while, as in Cloudflare incidents) no longer fails its snapshot: the build waits and runs it again once storage answers.
