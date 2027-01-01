# Hear it with the room

Status: draft. Design and prototype verdict first; no product code until the coordinator replies.

Friends sing along over Discord voice while one of them shares live music through AudioMosh. The sharer hears their own player at once. Everyone else hears it about 250 ms plus the network later (ARCHITECTURE.md, Latency to the host). The others sing in time with what they hear, so the sharer hears the singing late by the whole AudioMosh delay plus Discord's own delay, and cannot sing in unison. The owner asked on 2027-01-01 for the sharer to hear the music "more in time with peoples latency irl", and how accurate that latency is.

Sections to come, each with its evidence: silencing a captured app per OS, the delay to apply, accuracy, the queue workaround, and the staged plan.
