use std::{env, process::ExitCode};

pub(super) fn register() -> ExitCode {
    match install() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Cortland could not register its Start menu shortcut: {error}");
            ExitCode::FAILURE
        }
    }
}

fn install() -> Result<(), Box<dyn std::error::Error>> {
    let executable = env::current_exe()?;
    let programs = cortland_platform::windows_shell::start_menu_programs()?;
    let temporary = tempfile::Builder::new()
        .suffix(".lnk")
        .tempfile_in(&programs)?
        .into_temp_path();
    cortland_platform::windows_shell::write_start_menu_shortcut(&executable, &temporary)?;
    temporary.persist(programs.join("Cortland.lnk"))?;
    Ok(())
}
