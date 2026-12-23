//! Where one agent process each is given what must not be in its argv, under
//! the data folder: keys and memory in plain text. A file goes with its process;
//! a host clears the folders when it starts, and a backup leaves them out.

/// Claude's `--mcp-config`.
pub const CLAUDE_MCP: &str = "tmp/claude-mcp";
/// omp's `--append-system-prompt`.
pub const OMP_OPENINGS: &str = "tmp/omp-openings";
/// omp's `-e`: the capability packs' MCP servers.
pub const OMP_PACKS: &str = "tmp/omp-packs";

pub const FOLDERS: [&str; 3] = [CLAUDE_MCP, OMP_OPENINGS, OMP_PACKS];
