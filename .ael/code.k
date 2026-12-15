import ael.impl
import ael.ref

impl.Bind(ref.component("app")) { owns = [impl.glob("crates/app/src/outside.rs"), impl.glob("crates/app/src/main.rs")] }
impl.Bind(ref.component("rules")) { owns = [impl.glob("crates/core/**")] }
impl.Bind(ref.component("voice")) { owns = [impl.glob("crates/voice/**")] }
impl.Bind(ref.component("brain")) { owns = [impl.glob("crates/brain/**")] }
impl.Bind(ref.component("agents")) { owns = [impl.glob("crates/agents/**")] }
impl.Bind(ref.component("screen")) { owns = [impl.glob("crates/app/**")] }

impl.Bind(ref.invariant("mic_only_while_held")) {
    verified_by = [
        impl.symbol("mic_only_while_held", file = "crates/voice/tests/hearing.rs")
        impl.symbol("the_microphone_closes_when_the_session_dies_under_a_held_button", file = "crates/voice/tests/hearing.rs")
        impl.symbol("records_only_between_mic_down_and_mic_up", file = "crates/core/tests/flow.rs")
    ]
}

impl.Bind(ref.invariant("risky_work_needs_consent")) {
    verified_by = [
        impl.symbol("a_command_runs_only_after_a_yes_to_that_very_request", file = "crates/agents/tests/sessions.rs")
        impl.symbol("a_yes_never_passes_to_a_request_that_took_over_the_number", file = "crates/agents/tests/sessions.rs")
        impl.symbol("a_no_by_button_or_word_means_it_never_runs", file = "crates/app/tests/outside.rs")
        impl.symbol("closing_the_app_is_never_a_yes", file = "crates/agents/tests/sessions.rs")
        impl.symbol("a_yes_answers_only_what_was_asked_before_the_user_began_to_speak", file = "crates/core/tests/flow.rs")
        impl.symbol("the_same_request_number_on_another_job_is_another_request", file = "crates/core/tests/flow.rs")
    ]
}
