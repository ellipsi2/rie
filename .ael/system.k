import ael
import ael.ref

# Components

ael.Component("app") {
    title = "rie-bot"
    statement = "Mac app in which the user talks to one bot that manages coding agents. Joins the parts: carries out what the rules decide and sends back what happened."
    uses = [
        ael.Use(ref.component("screen")) { purpose = "Opens the window." }
        ael.Use(ref.component("voice")) { purpose = "Listens and speaks." }
        ael.Use(ref.component("brain")) { purpose = "Thinks about what was said." }
        ael.Use(ref.component("agents")) { purpose = "Runs the jobs." }
        ael.Use(ref.component("rules")) { purpose = "Decides what follows from what happened." }
    ]
}

ael.Component("rules") {
    title = "Rules"
    parent = ref.component("app")
    statement = "What the app knows and how it changes: jobs, conversation, microphone, requests, lessons. Takes one input, returns the effects to carry out, touches nothing outside. Holds the one table of every choice between quality, speed and cost."
    preserves = [ref.invariant("mic_only_while_held"), ref.invariant("risky_work_needs_consent")]
}

ael.Component("voice") {
    title = "Voice"
    parent = ref.component("app")
    statement = "Captures the microphone while the microphone button is held, turns speech into text and plays spoken replies. Lists the connected microphones and the voices of the account."
    uses = [
        ael.Use(ref.component("elevenlabs")) { purpose = "Speech to text and text to speech." }
        ael.Use(ref.component("rune")) { purpose = "Opens the microphone and the speaker." }
        ael.Use(ref.component("rules")) { purpose = "Reports what was heard and spoken." }
    ]
    forbids = [ael.Forbid(ref.component("agents")) { per = [ref.decision("claude_code_is_the_brain")] }]
    preserves = [ref.invariant("mic_only_while_held")]
}

ael.Component("brain") {
    title = "Brain"
    parent = ref.component("app")
    statement = "Leads the work towards what the user said: divides a goal into jobs, keeps the plan, and answers with words and actions; it carries out nothing itself. Decides without being asked when a job's turn ends or a job asks for something, and can read and search in the project folders and the jobs' worktrees to check a result, but change nothing. Looks at a finished job that the user or rie had to correct for one lesson about wording the next job in that project."
    uses = [
        ael.Use(ref.component("claude_code")) { purpose = "Reasoning runs in the Claude Code signed in on this Mac." }
        ael.Use(ref.component("rules")) { purpose = "Reads the moment and reports the reply." }
    ]
    forbids = [ael.Forbid(ref.component("agents")) { per = [ref.decision("tool_safety_first")] }]
}

ael.Component("agents") {
    title = "Agents"
    parent = ref.component("app")
    statement = "Runs Claude Code, Codex and Antigravity sessions and reports in one form what they say and change, each step as it begins and ends, and approval requests."
    uses = [
        ael.Use(ref.component("claude_code")) { purpose = "Runs Claude Code work." }
        ael.Use(ref.component("codex")) { purpose = "Runs Codex work." }
        ael.Use(ref.component("antigravity")) { purpose = "Runs Antigravity work." }
        ael.Use(ref.component("rules")) { purpose = "Reports what each session does." }
    ]
    preserves = [ref.invariant("risky_work_needs_consent")]
}

ael.Component("screen") {
    title = "Screen"
    parent = ref.component("app")
    statement = "One regular window with an ordinary chat layout: a list of rie and each agent's jobs, and the selected conversation, or the settings in its place."
    uses = [
        ael.Use(ref.component("rune")) { purpose = "Windows, layout and drawing." }
        ael.Use(ref.component("rules")) { purpose = "Shows the state and sends what the user does." }
    ]
}

# Outside this repository

ael.Component("elevenlabs") {
    title = "ElevenLabs"
    external = True
    statement = "Speech recognition and speech synthesis service."
}

ael.Component("claude_code") {
    title = "Claude Code"
    external = True
    statement = "Claude Code command line tool installed on this Mac."
}

ael.Component("codex") {
    title = "Codex"
    external = True
    statement = "Codex command line tool shipped inside the ChatGPT app."
}

ael.Component("antigravity") {
    title = "Antigravity"
    external = True
    statement = "Antigravity command line tool."
}

ael.Component("rune") {
    title = "Rune"
    external = True
    statement = "Native Rust interface framework from anomalyco."
}

# Decisions the user made

ael.Decision("claude_code_is_the_brain") {
    title = "Claude Code is the brain"
    statement = "ElevenLabs only hears and speaks; understanding and delegation run in the Claude Code on this Mac."
    rationale = "The user chose it on 2026-12-15; it needs no separate Claude API key."
    rejected_alternatives = {
        claude_api = "Needs a separate API key and is billed apart from the existing account."
        elevenlabs_agent = "Conversation and work contents would pass through ElevenLabs."
    }
    governs = [ref.component("brain"), ref.component("voice")]
}

ael.Decision("hold_to_talk") {
    title = "Hold to talk"
    statement = "The bot listens only while the on-screen microphone button is held down; there is no keyboard key."
    rationale = "The user chose it on 2026-12-15; it lets in the least background sound."
    rejected_alternatives = {
        toggle = "Leaves the microphone open between sentences."
        wake_word = "Keeps the microphone on all the time."
    }
    governs = [ref.component("voice")]
}

ael.Decision("tool_safety_first") {
    title = "Each tool's safety mode decides first"
    statement = "Agents run in their own automatic safety mode; what it hands to a person is approved by voice or by a button."
    rationale = "The user asked for consent on risky work, with each tool's automatic safety mode as the first gate."
    governs = [ref.component("agents"), ref.component("screen"), ref.component("voice")]
}

ael.Decision("plain_chat_window") {
    title = "One ordinary chat window"
    statement = "The interface is one regular window with an ordinary chat layout; nothing floats over the screen or over the window's own content."
    rationale = "The user rejected every floating design on 2026-12-15 and forbade overlay-based interfaces."
    rejected_alternatives = {
        floating_talk_window = "An overlay; the user forbade it."
        popups_and_sheets = "They cover the conversation; questions appear as messages instead."
    }
    governs = [ref.component("screen")]
}

ael.Decision("one_session_per_job") {
    title = "One session per job"
    statement = "Every job handed to an agent runs in its own session, with its own conversation, stop and approval; one agent may run several jobs at once."
    rationale = "The user chose it on 2026-12-15."
    rejected_alternatives = {
        session_per_project = "Jobs in one project would have to wait for each other."
        session_per_agent = "Jobs from different projects would mix in one conversation."
    }
    governs = [ref.component("agents"), ref.component("screen")]
}

ael.Decision("worktree_per_job") {
    title = "A working folder per job"
    statement = "Each job in a Git project works in its own worktree, so jobs never overwrite each other's files."
    rationale = "The user chose it on 2026-12-15."
    rejected_alternatives = {
        queue = "The second job would wait for the first."
        shared_folder = "Two jobs could edit the same file."
    }
    governs = [ref.component("agents")]
}

ael.Decision("rie_picks_agent") {
    title = "rie picks the agent when none is named"
    statement = "rie chooses a fitting agent, starts the job and says which agent has it."
    rationale = "The user chose it on 2026-12-15."
    governs = [ref.component("brain")]
}

ael.Decision("user_clears_jobs") {
    title = "Finished jobs stay until cleared"
    statement = "A finished job stays in the list until the user clears it."
    rationale = "The user chose it on 2026-12-15."
    governs = [ref.component("screen")]
}

ael.Decision("brings_jobs_to_their_end") {
    title = "rie brings a goal to its end by itself"
    statement = "rie keeps a plan of the user's goal. When an agent's turn ends or an agent asks for something, one brain run checks the result, corrects the job, starts the next step or settles a question of technique without being asked. While work goes on it only writes what it did; it speaks when the goal is reached, when only the user can settle something, or when it has to stop. What has to come back from outside goes to another agent or is tried again every ten minutes. Three turns in a row in which nothing worked, or the number of acts set in the settings, end in a question. Anything the user says starts the count again."
    rationale = "The user asked for it on 2026-12-16, after a job had stopped twice and waited for their word, and on 2026-12-17 handed over a plan that makes rie lead the work, with a limit of 10. The assistant picked the ten minutes and the three turns."
    rejected_alternatives = {
        only_after_errors = "The job that led to this said in its last report that it was not done; without the error it would have been announced as finished."
        another_permission_mode = "Getting past an unchecked command by dropping the check would break the rule that risky work needs consent."
    }
    governs = [ref.component("brain"), ref.component("rules"), ref.component("agents")]
}

ael.Decision("next_job_takes_over_the_folder") {
    title = "A job can take over from another"
    statement = "A job that builds on an ended job of the same project begins in a new worktree at that job's last commit, with its uncommitted changes and new files. Independent jobs begin from the project."
    rationale = "The plan the user handed over on 2026-12-17 asks for it; without it the next agent sees nothing of what the one before did."
    governs = [ref.component("agents"), ref.component("rules"), ref.component("brain")]
}

ael.Decision("learns_from_corrections") {
    title = "rie learns from corrected jobs"
    statement = "When a job ends after the user or rie had to correct it, one extra brain run looks for at most one lesson. A lesson must quote the correction it rests on, is offered only for jobs in the same project, is written in the conversation, and can be forgotten by asking or turned off in the settings."
    rationale = "The user asked on 2026-12-16 to apply github.com/google-research/harness2 to rie without naming a part. This is its harnessing-level recursion; the assistant picked the part and the starting value, on."
    rejected_alternatives = {
        propose_probe_compose = "Its task-level recursion runs each task at least four times, and every run here is paid work in a real project."
        look_at_every_job = "Costs a run for each job although one that went well the first time has nothing to compare."
    }
    governs = [ref.component("brain"), ref.component("rules")]
}

ael.Decision("pixel_theme") {
    title = "Pixel theme"
    statement = "Avatars, job state marks and the voice wave are pixel art in the manner of uxpilot.ai/labs; text uses the Mac system font."
    rationale = "The user named that site's pixel art family as the design reference on 2026-12-15."
    governs = [ref.component("screen")]
}

# Guarantees

ael.Invariant("mic_only_while_held") {
    title = "Microphone only while held"
    category = "security"
    statement = "No microphone sound is recorded or sent unless the microphone button is held down."
    scope = [ref.component("voice")]
}

ael.Invariant("risky_work_needs_consent") {
    title = "Risky work needs consent"
    category = "safety"
    statement = "A request that a tool's safety mode hands to a person never proceeds without the user's yes. On its own rie can only refuse it."
    scope = [ref.component("agents"), ref.component("rules"), ref.component("brain")]
}
