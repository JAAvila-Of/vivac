// Written by `vivac setup opencode`; `vivac setup opencode --undo` removes it.
// It holds no vivac logic. It hands the vivac binary a session id, the
// session's folder, the text of each message, the path of each file read or
// edited and the command of a shell that may name a file of secrets, and passes
// on what the binary prints. The binary keeps neither.
import { Plugin } from "@opencode/plugin"
import { spawn } from "node:child_process"

type Session = { child: boolean; directory: string; opening: string; turn: string }

const TIMEOUT_MS = 30_000
const UNREACHABLE =
  "vivac could not run from OpenCode, so this session has no project context from it. " +
  "Native work can continue; run vivac doctor opencode in the project. " +
  "Tell the person this at the start of your reply."
const FILE_TOOLS = new Set(["read", "write", "edit"])
// A superset of the names that usually hold secrets; the binary decides the exact class.
const SECRET_NAMES = /\.env|appsettings|application|secrets|credentials|compose/i
const TURN_ENDS = new Set([
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
])

// What the binary prints, or undefined when it could not be run at all.
function vivac(command: "start" | "prompt" | "tool" | "end" | "ended", payload: object): Promise<string | undefined> {
  return new Promise((resolve) => {
    let out = ""
    let settled = false
    const settle = (value: string | undefined) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      resolve(value)
    }
    const child = spawn("vivac", ["session", command, "--hook", "--context", "opencode"], {
      stdio: ["pipe", "pipe", "ignore"],
      windowsHide: true,
    })
    const timer = setTimeout(() => {
      child.kill()
      settle(undefined)
    }, TIMEOUT_MS)
    child.stdout.setEncoding("utf8")
    child.stdout.on("data", (chunk: string) => {
      out += chunk
    })
    child.on("error", () => settle(undefined))
    child.on("close", () => settle(out.trim()))
    child.stdin.on("error", () => {})
    child.stdin.end(JSON.stringify(payload))
  })
}

export default Plugin.define({
  id: "vivac",
  async setup(ctx) {
    const sessions = new Map<string, Promise<Session>>()

    const opening = async (sessionID: string, directory: string, source: string) =>
      (await vivac("start", { sessionID, directory, source })) ?? UNREACHABLE

    // A subagent runs in a child session; it opens no vivac session of its own.
    const session = (sessionID: string): Promise<Session> => {
      let known = sessions.get(sessionID)
      if (!known) {
        known = (async () => {
          const info: any = await Promise.resolve(ctx.session.get({ sessionID })).catch(() => undefined)
          const directory: string = info?.location?.directory ?? ctx.location.directory
          if (info?.parentID) return { child: true, directory, opening: "", turn: "" }
          return { child: false, directory, opening: await opening(sessionID, directory, "unknown"), turn: "" }
        })()
        sessions.set(sessionID, known)
      }
      return known
    }

    await ctx.session.hook("prompt", async (event: any) => {
      const s = await session(event.sessionID)
      if (s.child) return
      s.turn =
        (await vivac("prompt", { sessionID: event.sessionID, directory: s.directory, prompt: event.prompt?.text })) ?? ""
    })

    // A file the agent reads or edits: the notes vivac has for it go at the end
    // of the tool's own result, which is what the model reads next. A search or a
    // shell command is handed over only when it names a file that may hold secrets,
    // so no command starts a process of its own.
    await ctx.tool.hook("execute.after", async (event: any) => {
      const watched =
        FILE_TOOLS.has(event.tool) ||
        (event.tool === "grep" && SECRET_NAMES.test(String(event.input?.path ?? ""))) ||
        (event.tool === "shell" && SECRET_NAMES.test(String(event.input?.command ?? "")))
      if (!watched || event.status !== "completed" || !event.result) return
      const s = await session(event.sessionID)
      // A child session gets no notes, but what it reads flows back to its parent.
      if (s.child) {
        await vivac("tool", {
          sessionID: event.sessionID,
          directory: s.directory,
          tool: event.tool,
          path: event.input?.path,
          command: event.input?.command,
          workdir: event.input?.workdir,
          child: true,
        })
        return
      }
      const text = await vivac("tool", {
        sessionID: event.sessionID,
        directory: s.directory,
        tool: event.tool,
        path: event.input?.path,
        command: event.input?.command,
        workdir: event.input?.workdir,
      })
      if (!text) return
      if (typeof event.result.output === "string") event.result.output += "\n" + text
      if (Array.isArray(event.result.content)) event.result.content.push({ type: "text", text })
    })

    // Runs before every model call. What it adds stays out of the history, so
    // the opening reaches every call, after a resume or a compaction too.
    await ctx.session.hook("context", async (event: any) => {
      const s = await session(event.sessionID)
      if (s.child) return
      for (const text of [s.opening, s.turn]) {
        if (text) event.system.push({ type: "text", text })
      }
    })

    const abort = new AbortController()
    void (async () => {
      for await (const event of ctx.event.subscribe({ signal: abort.signal }) as AsyncIterable<any>) {
        const sessionID: string | undefined = event?.data?.sessionID
        const known = sessionID ? sessions.get(sessionID) : undefined
        if (!sessionID || !known) continue
        // Sent when the session is deleted from OpenCode's list or its CLI. A session this server
        // has not seen is not ended here, and the 30-minute rule applies to it.
        if (event.type === "session.deleted") {
          sessions.delete(sessionID)
          if (!(await known).child) void vivac("ended", { sessionID })
          continue
        }
        if (TURN_ENDS.has(event.type)) {
          const s = await known
          if (s.child) continue
          s.turn = ""
          void vivac("end", { sessionID, directory: s.directory })
        } else if (event.type === "session.compaction.ended") {
          const s = await known
          if (!s.child) void opening(sessionID, s.directory, "compact").then((text) => (s.opening = text))
        }
      }
    })().catch(() => {})
    return () => abort.abort()
  },
})
