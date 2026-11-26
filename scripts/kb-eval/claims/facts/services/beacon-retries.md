---
id: 00000000-0000-4000-8000-000000000005
title: Beacon retry limit
tags: beacon, retries
updated: 2026-09-12T00:00:00Z
---
- Beacon retries a failed delivery at most 3 times when the caller is a claude-p session.
  {about: beacon#retry-limit; ctx: session=claude-p; from: 2026-09-10; recorded: 2026-09-12; status: current; kind: value; ev: task 4222} ^c-0c3d01
- Beacon retries a failed delivery at most 10 times when the caller is an interactive session.
  {about: beacon#retry-limit; ctx: session=interactive; from: 2026-09-10; recorded: 2026-09-12; status: current; kind: value; ev: task 4222} ^c-0c3d02
