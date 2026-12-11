---
{
  "type": "tool",
  "name": "notes",
  "description": "A tool an agent keeps notes with, each a value under a key, and sends them to other agents or asks other agents for theirs with.",
  "schema": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Arguments",
    "description": "The arguments a tool of this image is made with: none.\n\nThat there are none is what lets one agent's Notes reach another's:\nevery agent that declares this image the same way declares one\ndependency template, and each agent's Notes is that template's tool\nof that agent's. See [`peers`](crate::peers).",
    "type": "object",
    "additionalProperties": false
  },
  "memory": 134217728,
  "disk": 1073741824,
  "mode": "lazy",
  "scope": "instance",
  "api": true
}
---

# Notes
