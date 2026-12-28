"use strict";
// Release snapshot of Soulsteads products and the supported upstream Hindsight wheel.
// This is reference information, not an installed version, a package source or upgrade authority.
const softwareCatalog = [
  {
    "kind": "messaging",
    "repo": "soulsteads-agent-messaging",
    "tag": "v0.7.0",
    "summary": "Talk to agents from chat apps or a browser."
  },
  {
    "kind": "harness",
    "repo": "soulsteads-agent-harness",
    "tag": "v0.2.0",
    "summary": "Run agents, delegate work, and keep long tasks moving."
  },
  {
    "kind": "workboard",
    "repo": "soulsteads-agent-workboard",
    "tag": "v0.5.0",
    "summary": "Share tasks, ownership, review, and progress."
  },
  {
    "kind": "forge",
    "repo": "soulsteads-agent-forge",
    "tag": "v0.4.0",
    "summary": "Schedule workflows and inspect their runs."
  },
  {
    "kind": "home",
    "repo": "soulsteads-agent-home",
    "tag": "v0.4.0",
    "summary": "Keep an agent’s instructions, skills, and memory portable."
  },
  {
    "kind": "skillstore",
    "repo": "soulsteads-agent-skillstore",
    "tag": "v0.3.0",
    "summary": "Publish and install reviewed versions of agent skills."
  },
  {
    "kind": "router",
    "repo": "soulsteads-model-router",
    "tag": "v0.4.0",
    "summary": "Route model requests to inference servers you choose."
  },
  {
    "kind": "gateway",
    "repo": "soulsteads-agent-gateway",
    "tag": "v0.2.0",
    "summary": "Give agents access to specific external actions without handing them credentials."
  },
  {
    "kind": "manager",
    "repo": "soulsteads-agent-manager",
    "tag": "v0.2.0",
    "summary": "See and manage registered agents and services across machines."
  },
  {
    "kind": "acp",
    "repo": "soulsteads-acp",
    "tag": "v0.2.0",
    "summary": "Connect agent clients and servers over ACP."
  },
  {
    "kind": "computer",
    "repo": "soulsteads-agent-computer",
    "tag": "v0.2.0",
    "summary": "Run agent workloads in isolated workspaces."
  },
  {
    "kind": "chat-connector",
    "repo": "soulsteads-chat-connector",
    "tag": "v0.2.0",
    "summary": "Build chat integrations with the standalone connector SDK."
  },
  {
    "kind": "hindsight",
    "repo": "hindsightai/hindsight",
    "upstream": true,
    "tag": "v1.4.1",
    "summary": "Run an independent memory API for your agents."
  },
  {
    "kind": "skillstore-rust",
    "repo": "soulsteads-agent-skillstore",
    "tag": "rust-v0.2.0-beta.1",
    "prerelease": true,
    "summary": "Try the separate native Skillstore beta and its private registry."
  }
];
