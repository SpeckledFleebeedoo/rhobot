use parse_wiki_text::{Configuration, Node};
use poise::CreateReply;
use poise::serenity_prelude::{
    AutocompleteChoice, Colour, CreateAllowedMentions, CreateAutocompleteResponse, CreateEmbed,
};
use serde::Deserialize;
use std::error::Error as StdError;
use std::fmt::Debug;
use std::{error, fmt, fmt::Write};
use tracing::error;

use crate::formatting_tools::DiscordFormat;
use crate::{Context, Error};

#[allow(clippy::enum_variant_names)]
#[derive(Debug)]
pub enum WikiError {
    BadStatusCode(String),
    ReqwestError(Box<reqwest::Error>),
    SendMessageFailed(Box<serenity::Error>),
    UrlParseError(url::ParseError),
    MediaWikiError(String),
}

impl fmt::Display for WikiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadStatusCode(status) => f.write_str(&format!(
                "Received HTTP status code {status} while accessing wiki."
            )),
            Self::ReqwestError(error) => {
                if let Some(source) = error.source() {
                    write!(f, "Error retrieving wiki page: {error}: {source}")
                } else {
                    write!(f, "Error retrieving wiki page: {error}")
                }
            }
            Self::SendMessageFailed(error) => write!(f, "Failed to send message: {error}"),
            Self::UrlParseError(error) => write!(f, "Failed to parse wiki url: {error}"),
            Self::MediaWikiError(error) => write!(f, "Mediawiki error: {error}"),
        }
    }
}

impl error::Error for WikiError {}

impl From<serenity::Error> for WikiError {
    fn from(value: serenity::Error) -> Self {
        Self::SendMessageFailed(Box::new(value))
    }
}

impl From<reqwest::Error> for WikiError {
    fn from(value: reqwest::Error) -> Self {
        Self::ReqwestError(Box::new(value))
    }
}

impl From<url::ParseError> for WikiError {
    fn from(value: url::ParseError) -> Self {
        Self::UrlParseError(value)
    }
}

struct Metadata<'a> {
    current_page: &'a str,
    displaytitle: Option<String>,
    infobox: Option<String>,
    thumbnail: Option<String>,
    length_goal: usize,
    length_goal_met: bool,
}

impl<'a> Metadata<'a> {
    const fn new(current_page: &'a str, length_goal: usize) -> Self {
        Self {
            current_page,
            displaytitle: None,
            infobox: None,
            thumbnail: None,
            length_goal,
            length_goal_met: false,
        }
    }
}

trait Format {
    fn format(&self, s: &mut String, meta: &mut Metadata) -> std::fmt::Result;
}

impl Format for parse_wiki_text::Node<'_> {
    #[allow(clippy::too_many_lines)]
    fn format(&self, s: &mut String, meta: &mut Metadata) -> std::fmt::Result {
        if meta.length_goal_met {
            return Ok(());
        }
        match self {
            Node::Bold { .. } => write!(s, "**"),
            Node::BoldItalic { .. } => write!(s, "***"),
            Node::ExternalLink { nodes, .. } => {
                let node_str = nodes.iter().fold(String::new(), |mut acc, node| {
                    let _ = node.format(&mut acc, meta);
                    acc
                });
                match node_str.split_once(' ') {
                    Some((link, mask)) => write!(s, "[{mask}]({link})"),
                    None => write!(s, "{node_str}"),
                }
            }
            Node::Heading { level, nodes, .. } => {
                // == Section ==
                if s.len() >= meta.length_goal {
                    meta.length_goal_met = true;
                    return Ok(());
                }
                let node_str = nodes.iter().fold(String::new(), |mut acc, node| {
                    let _ = node.format(&mut acc, meta);
                    acc
                });
                writeln!(
                    s,
                    "\n{} {node_str}",
                    "#".repeat(std::cmp::min(*level, 3) as usize)
                )
            }
            Node::HorizontalDivider { .. } => write!(s, "\n---\n"),
            Node::Italic { .. } => write!(s, "*"),
            Node::Link { target, text, .. } => {
                let node_str = text.iter().fold(String::new(), |mut acc, node| {
                    let _ = node.format(&mut acc, meta);
                    acc
                });
                let mut target_formatted = target.replace(' ', "_");
                if target_formatted.starts_with('#') {
                    target_formatted = format!("{}{target_formatted}", meta.current_page);
                }
                write!(
                    s,
                    "[{node_str}](https://wiki.factorio.com/{target_formatted})"
                )
            }
            Node::OrderedList { items, .. } => {
                let node_str = items.iter().fold(String::new(), |mut node_output, item| {
                    let _ = write!(
                        node_output,
                        "\n0. {}",
                        item.nodes
                            .iter()
                            .fold(String::new(), |mut item_output, node| {
                                let _ = node.format(&mut item_output, meta);
                                item_output
                            })
                    );
                    node_output
                });
                write!(s, "{node_str}")
            }
            Node::ParagraphBreak { .. } => write!(s, "\n\n"),
            Node::Preformatted { nodes, .. } => {
                let node_str = nodes.iter().fold(String::new(), |mut acc, node| {
                    let _ = node.format(&mut acc, meta);
                    acc
                });
                writeln!(s, "```{node_str}```")
            }
            Node::StartTag {
                name: std::borrow::Cow::Borrowed("code"),
                ..
            }
            | Node::EndTag {
                name: std::borrow::Cow::Borrowed("code"),
                ..
            } => {
                write!(s, "`")
            }
            Node::Tag { name, nodes, .. } => format_tag(name, nodes, s, meta),
            Node::Text { value, .. } => write!(s, "{value}"),
            Node::UnorderedList { items, .. } => {
                let node_str = items.iter().fold(String::new(), |mut node_output, item| {
                    let _ = write!(
                        node_output,
                        "\n- {}",
                        item.nodes
                            .iter()
                            .fold(String::new(), |mut item_output, node| {
                                let _ = node.format(&mut item_output, meta);
                                item_output
                            })
                    );
                    node_output
                });
                write!(s, "{node_str}")
            }
            Node::Template {
                name, parameters, ..
            } => format_template(name, parameters, s, meta),
            Node::CharacterEntity { character, .. } => write!(s, "{character}"),
            Node::Table { rows, .. } => {
                for row in rows {
                    for cell in &row.cells {
                        let node_str = cell.content.iter().fold(String::new(), |mut acc, node| {
                            let _ = node.format(&mut acc, meta);
                            acc
                        });
                        let _ = writeln!(s, "{node_str}");
                    }
                }
                Ok(())
            }
            // Node::Parameter { default, end, name, start } => todo!(),
            // Node::Category { end, ordinal, start, target } => todo!(),
            // Node::Comment { end, start } => todo!(),
            // Node::DefinitionList { end, items, start } => todo!(),
            // Node::Image { end, start, target, text } => todo!(),
            // Node::MagicWord { end, start } => todo!(),
            // Node::Redirect { end, target, start } => todo!(),
            _ => Ok(()),
        }
    }
}

fn format_template(
    name: &[Node<'_>],
    parameters: &[parse_wiki_text::Parameter<'_>],
    s: &mut String,
    meta: &mut Metadata,
) -> Result<(), fmt::Error> {
    match name.first() {
        Some(Node::Text {
            value: "imagelink" | "Imagelink",
            ..
        }) => {
            let Some(par) = parameters.first() else {
                return Ok(());
            };
            let Some(Node::Text { value, .. }) = par.value.first() else {
                return Ok(());
            };
            // Assumes imagelinks never have a custom caption.
            write!(
                s,
                "[{value}](https://wiki.factorio.com/{})",
                value.replace(' ', "_")
            )
        }
        Some(Node::Text {
            value: "About/Space age",
            ..
        }) => {
            writeln!(
                s,
                r"_[Space Age](https://wiki.factorio.com/Space\_Age) expansion exclusive feature._"
            )
        }
        Some(Node::Text {
            value: "Infobox", ..
        }) => {
            for p in parameters {
                if let Some(nodes) = &p.name
                    && let Some(Node::Text { value: "image", .. }) = nodes.first()
                {
                    let value_str = p.value.iter().fold(String::new(), |mut acc, node| {
                        let _ = node.format(&mut acc, meta);
                        acc
                    });
                    meta.thumbnail = Some(format!(
                        "https://wiki.factorio.com/images/{}",
                        value_str.replace(' ', "_").capitalize()
                    ));
                }
            }
            Ok(())
        }
        Some(Node::Text { value, .. }) if value.contains("DISPLAYTITLE") => {
            meta.displaytitle = Some(value.strip_prefix("DISPLAYTITLE:").unwrap().to_string());
            Ok(())
        }
        Some(Node::Text { value, .. }) if value.starts_with(":Infobox:") => {
            let page = value.strip_prefix(':').map(String::from);
            meta.infobox = page;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn format_tag(
    name: &str,
    nodes: &[Node<'_>],
    s: &mut String,
    meta: &mut Metadata,
) -> Result<(), fmt::Error> {
    match name {
        "syntaxhighlight" => {
            let node_str = nodes.iter().fold(String::new(), |mut acc, node| {
                let _ = node.format(&mut acc, meta);
                acc
            });
            writeln!(s, "```lua\n{node_str}```")
        }
        "nowiki" | "onlyinclude" | "includeonly" => {
            let node_str = nodes.iter().fold(String::new(), |mut acc, node| {
                let _ = node.format(&mut acc, meta);
                acc
            });
            write!(s, "{node_str}")
        }
        _ => {
            let node_str = nodes.iter().fold(String::new(), |mut acc, node| {
                let _ = node.format(&mut acc, meta);
                acc
            });
            write!(s, "TAG {name}: {node_str}")
        }
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(untagged)]
enum PageResponse {
    Ok(ContentResponse),
    Err(ErrorResponse),
}

#[derive(Deserialize, Debug, Clone)]
struct ContentResponse {
    parse: Parse,
}

#[derive(Deserialize, Debug, Clone)]
struct Parse {
    title: String,
    wikitext: String,
}

#[derive(Deserialize, Debug, Clone)]
struct ErrorResponse {
    error: ErrorDetails,
}

#[derive(Deserialize, Debug, Clone)]
struct ErrorDetails {
    info: String,
}

// All language codes to account for future wiki expansion.
const LANG_CODES: [&str; 284] = [
    "/aa", "/ab", "/ae", "/af", "/ak", "/am", "/an", "/ar", "/ar-ae", "/ar-bh", "/ar-dz", "/ar-eg",
    "/ar-iq", "/ar-jo", "/ar-kw", "/ar-lb", "/ar-ly", "/ar-ma", "/ar-om", "/ar-qa", "/ar-sa",
    "/ar-sy", "/ar-tn", "/ar-ye", "/as", "/av", "/ay", "/az", "/ba", "/be", "/bg", "/bh", "/bi",
    "/bm", "/bn", "/bo", "/br", "/bs", "/ca", "/ce", "/ch", "/co", "/cr", "/cs", "/cu", "/cv",
    "/cy", "/da", "/de", "/de-at", "/de-ch", "/de-de", "/de-li", "/de-lu", "/div", "/dv", "/dz",
    "/ee", "/el", "/en", "/en-au", "/en-bz", "/en-ca", "/en-cb", "/en-gb", "/en-ie", "/en-jm",
    "/en-nz", "/en-ph", "/en-tt", "/en-us", "/en-za", "/en-zw", "/eo", "/es", "/es-ar", "/es-bo",
    "/es-cl", "/es-co", "/es-cr", "/es-do", "/es-ec", "/es-es", "/es-gt", "/es-hn", "/es-mx",
    "/es-ni", "/es-pa", "/es-pe", "/es-pr", "/es-py", "/es-sv", "/es-us", "/es-uy", "/es-ve",
    "/et", "/eu", "/fa", "/ff", "/fi", "/fj", "/fo", "/fr", "/fr-be", "/fr-ca", "/fr-ch", "/fr-fr",
    "/fr-lu", "/fr-mc", "/fy", "/ga", "/gd", "/gl", "/gn", "/gu", "/gv", "/ha", "/he", "/hi",
    "/ho", "/hr", "/hr-ba", "/hr-hr", "/ht", "/hu", "/hy", "/hz", "/ia", "/id", "/ie", "/ig",
    "/ii", "/ik", "/in", "/io", "/is", "/it", "/it-ch", "/it-it", "/iu", "/iw", "/ja", "/ji",
    "/jv", "/jw", "/ka", "/kg", "/ki", "/kj", "/kk", "/kl", "/km", "/kn", "/ko", "/kok", "/kr",
    "/ks", "/ku", "/kv", "/kw", "/ky", "/kz", "/la", "/lb", "/lg", "/li", "/ln", "/lo", "/ls",
    "/lt", "/lu", "/lv", "/mg", "/mh", "/mi", "/mk", "/ml", "/mn", "/mo", "/mr", "/ms", "/ms-bn",
    "/ms-my", "/mt", "/my", "/na", "/nb", "/nd", "/ne", "/ng", "/nl", "/nl-be", "/nl-nl", "/nn",
    "/no", "/nr", "/ns", "/nv", "/ny", "/oc", "/oj", "/om", "/or", "/os", "/pa", "/pi", "/pl",
    "/ps", "/pt", "/pt-br", "/pt-pt", "/qu", "/qu-bo", "/qu-ec", "/qu-pe", "/rm", "/rn", "/ro",
    "/ru", "/rw", "/sa", "/sb", "/sc", "/sd", "/se", "/se-fi", "/se-no", "/se-se", "/sg", "/sh",
    "/si", "/sk", "/sl", "/sm", "/sn", "/so", "/sq", "/sr", "/sr-ba", "/sr-sp", "/ss", "/st",
    "/su", "/sv", "/sv-fi", "/sv-se", "/sw", "/sx", "/syr", "/ta", "/te", "/tg", "/th", "/ti",
    "/tk", "/tl", "/tn", "/to", "/tr", "/ts", "/tt", "/tw", "/ty", "/ug", "/uk", "/ur", "/us",
    "/uz", "/ve", "/vi", "/vo", "/wa", "/wo", "/xh", "/yi", "/yo", "/za", "/zh", "/zh-cn",
    "/zh-hk", "/zh-mo", "/zh-sg", "/zh-tw", "/zu",
];

async fn get_mediawiki_page(name: &str) -> Result<Parse, WikiError> {
    let url = reqwest::Url::parse_with_params(
        "https://wiki.factorio.com/api.php?",
        &[
            ("action", "parse"),
            ("format", "json"),
            ("page", name),
            ("redirects", "1"),
            ("prop", "wikitext"),
            ("formatversion", "2"),
        ],
    )?;
    let user_agent = std::env::var("USER_AGENT").unwrap_or_else(|_| "Rhobot".to_string());
    let client = reqwest::Client::builder().user_agent(user_agent).build()?;
    let response = client.get(url).send().await?;
    match response.status() {
        reqwest::StatusCode::OK => (),
        _ => return Err(WikiError::BadStatusCode(response.status().to_string())),
    }
    let page: PageResponse = response.json().await?;
    match page {
        PageResponse::Ok(page_response) => Ok(page_response.parse),
        PageResponse::Err(error_response) => {
            Err(WikiError::MediaWikiError(error_response.error.info))
        }
    }
}

#[derive(Deserialize, Debug)]
struct WikiData {
    _search: String,
    titles: Vec<String>,
    _descriptions: Vec<String>,
    _urls: Vec<String>,
}

pub async fn opensearch_mediawiki(name: &str) -> Result<Vec<String>, WikiError> {
    let url = reqwest::Url::parse_with_params(
        "https://wiki.factorio.com/api.php",
        &[
            ("action", "opensearch"),
            ("format", "json"),
            ("search", name),
            ("namespace", "0|3000"),
            ("limit", "100"),
            ("formatversion", "2"),
        ],
    )?;
    let user_agent = std::env::var("USER_AGENT").unwrap_or_else(|_| "Rhobot".to_string());
    let client = reqwest::Client::builder().user_agent(user_agent).build()?;
    let response = client.get(url).send().await?;
    match response.status() {
        reqwest::StatusCode::OK => (),
        _ => return Err(WikiError::BadStatusCode(response.status().to_string())),
    }
    let json: WikiData = response.json().await?;
    if json.titles.is_empty() {
        return Ok(vec![]);
    }

    let mut output = Vec::new();

    for name in json.titles {
        if LANG_CODES.iter().any(|&langcode| name.ends_with(langcode)) {
            continue;
        }
        output.push(name);
    }
    Ok(output)
}

/// Link a wiki page. Can also be used inline with [[wiki search]].
#[poise::command(
    slash_command,
    install_context = "Guild|User",
    interaction_context = "Guild|BotDm|PrivateChannel"
)]
pub async fn wiki(
    ctx: Context<'_>,
    #[description = "Wiki page name"]
    #[autocomplete = "autocomplete_wiki"]
    name: String,
) -> Result<(), Error> {
    wiki_core(ctx, &name).await?;
    Ok(())
}

pub async fn wiki_core(ctx: Context<'_>, command: &str) -> Result<(), Error> {
    let embed = get_wiki_page(command).await?;
    let builder = CreateReply::default()
        .embed(embed)
        .reply(true)
        .allowed_mentions(CreateAllowedMentions::default());
    ctx.send(builder).await?;
    Ok(())
}

fn get_factorio_wiki_parser_config() -> Configuration {
    // Parser configuration for wiki.factorio.com
    Configuration::new(&parse_wiki_text::ConfigurationSource {
        category_namespaces: &["category"],
        extension_tags: &[
            "charinsert",
            "gallery",
            "imagemap",
            "indicator",
            "info",
            "langconvert",
            "nowiki",
            "pre",
            "section",
            "seo",
            "smwdoc",
            "source",
            "syntaxhighlight",
            "tabber",
        ],
        file_namespaces: &["file", "image"],
        link_trail: "abcdefghijklmnopqrstuvwxyz",
        magic_words: &[
            "expectunusedcategory",
            "forcetoc",
            "hiddencat",
            "index",
            "newsectionlink",
            "nocc",
            "nocontentconvert",
            "noeditsection",
            "nofactbox",
            "nogallery",
            "noindex",
            "nonewsectionlink",
            "notc",
            "notitleconvert",
            "notoc",
            "showfactbox",
            "staticredirect",
            "toc",
        ],
        protocols: &[
            "//",
            "bitcoin:",
            "ftp://",
            "ftps://",
            "geo:",
            "git://",
            "gopher://",
            "http://",
            "https://",
            "irc://",
            "ircs://",
            "magnet:",
            "mailto:",
            "mms://",
            "news:",
            "nntp://",
            "redis://",
            "sftp://",
            "sip:",
            "sips:",
            "sms:",
            "ssh://",
            "svn://",
            "tel:",
            "telnet://",
            "urn:",
            "worldwind://",
            "xmpp:",
        ],
        redirect_magic_words: &["redirect"],
    })
}

pub async fn get_wiki_page(search_result: &str) -> Result<CreateEmbed<'static>, WikiError> {
    let article = get_mediawiki_page(search_result).await?;
    let meta = &mut Metadata::new(search_result, 500);

    let parsed_text = get_factorio_wiki_parser_config()
        .parse(&article.wikitext)
        .nodes
        .iter()
        .fold(String::new(), |mut output, node| {
            let _ = node.format(&mut output, meta);
            output
        });

    if let Some(infobox_page) = &meta.infobox {
        meta.length_goal_met = false;
        let infobox = get_mediawiki_page(infobox_page).await?;

        // Parsing to update metadata table
        let _infobox_parsed = get_factorio_wiki_parser_config()
            .parse(&infobox.wikitext)
            .nodes
            .iter()
            .fold(String::new(), |mut output, node| {
                let _ = node.format(&mut output, meta);
                output
            });
    }

    let thumbnail_url = meta.thumbnail.clone().unwrap_or_default();
    let formatted_text = parsed_text.trim().replace("\n\n", "\n");

    let displaytitle = match meta.displaytitle {
        Some(ref t) => t.to_owned(),
        None => article.title.clone(),
    };

    let embed = CreateEmbed::new()
        .title(displaytitle.truncate_for_embed(256))
        .url(format!(
            "https://wiki.factorio.com/{}",
            article.title.replace(' ', "_")
        ))
        .description(formatted_text.truncate_for_embed(2048))
        .thumbnail(thumbnail_url, None)
        .color(Colour::ORANGE);
    Ok(embed)
}

async fn autocomplete_wiki<'a>(
    _ctx: Context<'a>,
    partial: &'a str,
) -> CreateAutocompleteResponse<'a> {
    if partial.is_empty() {
        return CreateAutocompleteResponse::new().add_choice("Main Page");
    }
    match opensearch_mediawiki(partial.trim()).await {
        Ok(r) => {
            let choices = r
                .into_iter()
                .take(25)
                .map(AutocompleteChoice::from)
                .collect::<Vec<AutocompleteChoice>>();
            CreateAutocompleteResponse::new().set_choices(choices)
        }
        Err(e) => {
            error!("Error searching wiki: {e}");
            CreateAutocompleteResponse::new()
        }
    }
}
