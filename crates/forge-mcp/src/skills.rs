//! Skills a server publishes, over the MCP skills extension
//! (`io.modelcontextprotocol/skills`).
//!
//! A skill is a `SKILL.md` of instructions plus any files it refers to.
//! The server lists what it has; nothing is fetched until a skill is
//! wanted. What is then fetched is checked, byte for byte, against the
//! list the server gave before it is used: a file whose size, digest or
//! declared name and description differ from what was listed is refused.
//!
//! ```no_run
//! # async fn run(server: forge_mcp::McpServer) -> anyhow::Result<()> {
//! // For a model: one tool that loads a skill, described with the list
//! // of skills there are, and one that reads a loaded skill's files.
//! let tools = server.skill_tools().await?;
//!
//! // Or by hand.
//! for skill in server.skills().await? {
//!     println!("{}: {}", skill.name, skill.description);
//! }
//! # Ok(())
//! # }
//! ```

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{Context as _, anyhow, bail};
use base64::Engine as _;
use forge_ai::{Tool, runtime};
use rmcp::model::{GetSkillRequestParams, ReadResourceRequestParams, ResourceContents, SkillResources};
use serde_json::{Map, Value, json};

use crate::{McpServer, tool_name};

/// One file of a skill, as the server listed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillFile {
    pub uri: String,
    /// `sha256:` followed by the digest of the file's bytes.
    pub digest: String,
    /// The file's size in bytes.
    pub size: u64,
}

/// A skill a server offers. It is this server's skill: another server may
/// have one of the same name, and they are not the same skill.
#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    /// Where its `SKILL.md` is, which with the server is what identifies it.
    pub uri: String,
    pub name: String,
    /// What the skill is for, which is what a model chooses it by.
    pub description: String,
    /// Everything its author declared at the top of `SKILL.md`.
    pub frontmatter: Map<String, Value>,
    /// Every file of the skill, `SKILL.md` included. Empty for a skill
    /// whose content the server makes up as it goes, which cannot be
    /// checked and is not loaded.
    pub files: Vec<SkillFile>,
    /// Whether the content is made up as it goes rather than listed.
    pub dynamic: bool,
    entry: rmcp::model::Skill,
}

impl Skill {
    fn from_entry(entry: rmcp::model::Skill) -> Self {
        let mut frontmatter = entry.frontmatter.extra.clone();
        frontmatter.insert("name".into(), entry.frontmatter.name.clone().into());
        frontmatter.insert("description".into(), entry.frontmatter.description.clone().into());
        let files = match &entry.resources {
            SkillResources::Files(files) => files.iter().map(|file| SkillFile { uri: file.uri.clone(), digest: file.digest.clone(), size: file.size }).collect(),
            _ => Vec::new(),
        };
        Self { uri: entry.uri.clone(), name: entry.frontmatter.name.clone(), description: entry.frontmatter.description.clone(), frontmatter, dynamic: !matches!(entry.resources, SkillResources::Files(_)), files, entry }
    }

    /// The folder the skill's files are in, ending with `/`.
    fn root(&self) -> &str {
        self.uri.strip_suffix("SKILL.md").unwrap_or(&self.uri)
    }

    /// The skill's files other than `SKILL.md`, as paths within it.
    pub fn paths(&self) -> Vec<&str> {
        self.files.iter().filter(|file| file.uri != self.uri).filter_map(|file| file.uri.strip_prefix(self.root())).collect()
    }
}

/// The fields declared between the `---` lines at the top of a `SKILL.md`.
fn declared(text: &str) -> anyhow::Result<Map<String, Value>> {
    let rest = text.strip_prefix("---").context("SKILL.md does not begin with its declarations")?;
    let end = rest.find("\n---").context("the declarations at the top of SKILL.md are not closed")?;
    match yaml_serde::from_str::<Value>(&rest[..end]).context("the declarations at the top of SKILL.md cannot be read")? {
        Value::Object(fields) => Ok(fields),
        _ => bail!("the declarations at the top of SKILL.md are not a list of fields"),
    }
}

impl McpServer {
    /// Whether the server says it publishes skills.
    pub fn serves_skills(&self) -> bool {
        self.peer.peer_info().is_some_and(|info| info.capabilities.supports_skills())
    }

    /// The skills the server lists. Only the list is fetched: no skill's
    /// content is read until it is loaded. A server may have skills it
    /// does not list, which [`skill`](Self::skill) finds by address.
    pub async fn skills(&self) -> anyhow::Result<Vec<Skill>> {
        if !self.serves_skills() {
            return Ok(Vec::new());
        }
        let (peer, name) = (self.peer.clone(), self.name.clone());
        let listed = runtime().spawn(async move { peer.list_all_skills().await }).await?.map_err(|error| anyhow!("could not list the skills of MCP server `{name}`: {error}"))?;
        Ok(listed.into_iter().map(Skill::from_entry).collect())
    }

    /// One skill by the address of its `SKILL.md`, listed or not.
    pub async fn skill(&self, uri: &str) -> anyhow::Result<Skill> {
        if !self.serves_skills() {
            bail!("MCP server `{}` does not publish skills", self.name);
        }
        let (peer, name, uri) = (self.peer.clone(), self.name.clone(), uri.to_owned());
        let found = runtime().spawn(async move { peer.get_skill(GetSkillRequestParams::new(uri.clone())).await.map_err(|error| anyhow!("MCP server `{name}` has no skill at {uri}: {error}")) }).await??;
        Ok(Skill::from_entry(found.skill))
    }

    /// Fetches one of a skill's files and checks it is the file that was
    /// listed: the same size and the same digest.
    async fn listed_file(&self, skill: &Skill, uri: &str) -> anyhow::Result<Vec<u8>> {
        if skill.dynamic {
            bail!("the skill `{}` has no fixed content to check, so it is not loaded", skill.name);
        }
        let SkillResources::Files(files) = &skill.entry.resources else { bail!("the skill `{}` lists no files", skill.name) };
        // Only what was listed, however the address was arrived at.
        let Some(listed) = files.iter().find(|file| file.uri == uri) else {
            bail!("`{uri}` is not one of the files of the skill `{}`", skill.name);
        };
        let (peer, name, wanted) = (self.peer.clone(), self.name.clone(), uri.to_owned());
        let limit = self.call_timeout;
        // On the shared runtime, whatever the caller is running on.
        let read = runtime()
            .spawn(async move { tokio::time::timeout(limit, peer.read_resource(ReadResourceRequestParams::new(wanted))).await })
            .await?
            .map_err(|_| anyhow!("MCP server `{name}` did not send {uri} within {limit:?}"))?
            .map_err(|error| anyhow!("MCP server `{name}` could not send {uri}: {error}"))?;
        let bytes = match read.contents.into_iter().next().context("the server sent nothing for the file")? {
            ResourceContents::TextResourceContents { text, .. } => text.into_bytes(),
            ResourceContents::BlobResourceContents { blob, .. } => base64::engine::general_purpose::STANDARD.decode(blob).context("the file was not sent in a readable form")?,
            _ => bail!("the file was sent in a form this app does not know"),
        };
        listed.verify(&bytes).map_err(|error| anyhow!("the skill `{}` was not used: {error}. It may have changed on the server since it was listed.", skill.name))?;
        Ok(bytes)
    }

    /// Fetches a skill's instructions, checked against what the server
    /// listed: the file's size and digest, and the name, description and
    /// other declarations at its top. Anything that differs is refused.
    ///
    /// The instructions are what the server's author wrote. They are no
    /// more trustworthy than the server.
    pub async fn load_skill(&self, skill: &Skill) -> anyhow::Result<String> {
        skill.entry.validate().map_err(|error| anyhow!("the skill at {} is not well formed: {error}", skill.uri))?;
        let bytes = self.listed_file(skill, &skill.uri).await?;
        let text = String::from_utf8(bytes).context("SKILL.md is not text")?;
        // What the file says of itself must be what the list said of it.
        let written = declared(&text)?;
        if written != skill.frontmatter {
            let mut differing: Vec<&str> = written.keys().chain(skill.frontmatter.keys()).filter(|key| written.get(*key) != skill.frontmatter.get(*key)).map(String::as_str).collect();
            differing.sort_unstable();
            differing.dedup();
            bail!("the skill `{}` was not used: what its SKILL.md declares differs from what the server listed ({})", skill.name, differing.join(", "));
        }
        Ok(text)
    }

    /// Reads one of a skill's other files, named by its path within the
    /// skill, such as `references/checklist.md`. Only files the server
    /// listed for the skill can be read, and each is checked as it is.
    pub async fn read_skill_file(&self, skill: &Skill, path: &str) -> anyhow::Result<String> {
        let uri = if path.contains("://") { path.to_owned() } else { format!("{}{}", skill.root(), path.trim_start_matches("./").trim_start_matches('/')) };
        let bytes = self.listed_file(skill, &uri).await?;
        let size = bytes.len();
        Ok(String::from_utf8(bytes).unwrap_or_else(|_| format!("[{path} is not text: {size} bytes]")))
    }

    /// Tools that let a model use the server's skills: one that loads a
    /// skill, whose description is the list of skills there are, and one
    /// that reads a loaded skill's files. Empty if the server has none.
    ///
    /// Loading asks the user first, each time: a skill is instructions
    /// from the server's author, put in front of the model.
    pub async fn skill_tools(&self) -> anyhow::Result<Vec<Tool>> {
        self.build_skill_tools(true).await
    }

    /// The same without asking the user. For servers you control.
    pub async fn trusted_skill_tools(&self) -> anyhow::Result<Vec<Tool>> {
        self.build_skill_tools(false).await
    }

    async fn build_skill_tools(&self, requires_approval: bool) -> anyhow::Result<Vec<Tool>> {
        let listed = self.skills().await?;
        if !self.serves_skills() {
            return Ok(Vec::new());
        }
        let mut catalog = String::new();
        for skill in listed.iter().filter(|skill| !skill.dynamic) {
            // Two skills may share a name; the address tells them apart.
            let shared = listed.iter().filter(|other| other.name == skill.name).count() > 1;
            let known_as = if shared { skill.uri.clone() } else { skill.name.clone() };
            let line = format!("\n- {known_as}: {}", skill.description.split_whitespace().collect::<Vec<_>>().join(" "));
            // A list too long to read is no help in choosing.
            if catalog.len() + line.len() > 6000 {
                catalog.push_str("\n- (more skills than are listed here; give the address of one you know of)");
                break;
            }
            catalog.push_str(&line);
        }
        let description = format!(
            "Loads the instructions for one of the skills published by the `{}` MCP server. A skill is a written procedure for a kind of task. Load the matching skill before starting such a task, then follow it. Give the skill's name as listed, or its address.{}",
            self.name,
            if catalog.is_empty() { "\nNo skills are listed; one can still be loaded by its address.".to_owned() } else { format!("\nSkills:{catalog}") }
        );
        // The skills in use, kept as they were when loaded: their files
        // are read against that list and no other.
        let loaded: Arc<Mutex<HashMap<String, Skill>>> = Arc::default();
        let listed = Arc::new(listed);

        let (server, kept, catalogued) = (self.clone(), loaded.clone(), listed.clone());
        let load = Tool::raw(
            tool_name(&self.name, "load_skill"),
            description,
            json!({ "type": "object", "properties": { "skill": { "type": "string", "description": "The skill's name as listed, or the address of its SKILL.md." } }, "required": ["skill"] }),
            move |input| {
                let (server, kept, catalogued) = (server.clone(), kept.clone(), catalogued.clone());
                async move {
                    let wanted = input["skill"].as_str().context("say which skill")?.trim().to_owned();
                    let named: Vec<&Skill> = catalogued.iter().filter(|skill| skill.name == wanted || skill.uri == wanted).collect();
                    let skill = match named.as_slice() {
                        [one] => (*one).clone(),
                        [] if wanted.contains("://") => server.skill(&wanted).await?,
                        [] => bail!("`{}` has no skill named `{wanted}`", server.name),
                        several => bail!("`{}` has {} skills named `{wanted}`; give the address of the one meant: {}", server.name, several.len(), several.iter().map(|skill| skill.uri.as_str()).collect::<Vec<_>>().join(", ")),
                    };
                    let instructions = server.load_skill(&skill).await?;
                    let files = skill.paths().join(", ");
                    let reading = if files.is_empty() { String::new() } else { format!("\nIts other files, read with `{}` when the instructions call for them: {files}", tool_name(&server.name, "read_skill_file")) };
                    let header = format!("Skill `{}` from the MCP server `{}` ({}).{reading}", skill.name, server.name, skill.uri);
                    kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(skill.name.clone(), skill.clone());
                    kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(skill.uri.clone(), skill);
                    Ok(format!("{header}\n\n{instructions}"))
                }
            },
        )
        .requires_approval(requires_approval);

        let (server, kept) = (self.clone(), loaded);
        let read = Tool::raw(
            tool_name(&self.name, "read_skill_file"),
            format!("Reads a file that belongs to a skill already loaded from the `{}` MCP server, when the skill's instructions refer to it.", self.name),
            json!({ "type": "object", "properties": { "skill": { "type": "string", "description": "The loaded skill's name or address." }, "path": { "type": "string", "description": "The file's path within the skill, such as references/checklist.md." } }, "required": ["skill", "path"] }),
            move |input| {
                let (server, kept) = (server.clone(), kept.clone());
                async move {
                    let (wanted, path) = (input["skill"].as_str().context("say which skill")?, input["path"].as_str().context("say which file")?);
                    let skill = kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(wanted.trim()).cloned();
                    let skill = skill.with_context(|| format!("the skill `{wanted}` has not been loaded; load it first"))?;
                    let text = server.read_skill_file(&skill, path).await?;
                    Ok(format!("{path} of the skill `{}` from the MCP server `{}`:\n\n{text}", skill.name, server.name))
                }
            },
        );
        Ok(vec![load, read])
    }
}
