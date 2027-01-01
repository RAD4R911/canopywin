use crate::model::{post,Ev};
use crate::util::*;
use std::{io::Write,process::{Command,Stdio},os::windows::process::CommandExt};
use serde_json::Value;

// The hook never returns a decision or saves tool arguments.
pub fn hook() {
    let Ok(v)=serde_json::from_reader::<_,Value>(std::io::stdin().lock()) else {return};
    let Some(id)=v["session_id"].as_str().filter(|s| valid_id(s)) else {return};
    let dir=data_dir().join("pending-codex");
    let path=dir.join(format!("{id}.pending"));
    match v["hook_event_name"].as_str() {
        Some("PermissionRequest") => {
            let _=std::fs::create_dir_all(dir);
            let _=std::fs::write(path,b"");
        }
        Some("PostToolUse"|"PostToolUseFailure"|"Stop"|"Interrupt"|"SessionEnd") => {let _=std::fs::remove_file(path);}
        _=>{}
    }
}

fn valid_id(id:&str)->bool{
    id.len()==36 && id.bytes().enumerate().all(|(i,c)| if matches!(i,8|13|18|23){c==b'-'}else{c.is_ascii_hexdigit()})
}

pub fn send(text:String,session:Option<String>){
    spawn("island-codex",move||{
        let result=run(&text,session.as_deref());
        let (answer,id)=result.unwrap_or_else(||("Couldn’t get a reply. Check Codex sign-in and try again.".into(),session));
        post(Ev::CodexAnswer(answer,id));
    });
}

pub fn reply(thread:Thread,text:String){
    spawn("codex-reply",move||{
        let result=resume(&thread,&text);
        post(Ev::SavedReply(thread.id,result));
    });
}

fn resume(thread:&Thread,text:&str)->Result<String,String>{
    use std::io::{BufRead,BufReader};
    let file=std::fs::File::open(&thread.path).map_err(|_|"Chat unavailable. Reopen Chats.")?;
    let recent=file.metadata().ok().and_then(|m|m.modified().ok()?.elapsed().ok()).is_some_and(|d|d.as_secs()<600);
    if recent && crate::src_codex::file_mid_turn(&thread.path){
        return Err("This chat is busy. Try again when the turn finishes.".into());
    }
    let line=BufReader::new(file).lines().next().and_then(Result::ok).ok_or("Missing session information")?;
    let meta:Value=serde_json::from_str(&line).map_err(|_|"Cannot read the chat workspace")?;
    if !valid_id(&thread.id) || meta["payload"]["id"]!=thread.id {return Err("Chat ID mismatch".into())}
    let dir=std::path::PathBuf::from(meta["payload"]["cwd"].as_str().ok_or("Missing workspace")?);
    if !dir.is_absolute() || !dir.is_dir(){return Err("The original workspace is unavailable.".into())}
    let (answer,id)=execute(text,Some(&thread.id),dir).ok_or("No reply. Check this chat in Codex.")?;
    if id.as_deref()!=Some(thread.id.as_str()){return Err("Codex returned a different chat".into())}
    Ok(answer)
}

fn run(text:&str,session:Option<&str>)->Option<(String,Option<String>)>{
    let dir=data_dir().join("island-chat");
    std::fs::create_dir_all(&dir).ok()?;
    execute(text,session,dir)
}

fn execute(text:&str,session:Option<&str>,dir:std::path::PathBuf)->Option<(String,Option<String>)>{
    let root=std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"OpenAI\Codex\bin");
    let exe=std::fs::read_dir(root).ok()?.flatten().map(|e|e.path().join("codex.exe"))
        .filter(|p|p.is_file()).max_by_key(|p|p.metadata().ok()?.modified().ok())?;
    let mut cmd=Command::new(exe);
    cmd.current_dir(dir).creation_flags(0x08000000).arg("exec");
    if let Some(id)=session.filter(|s|valid_id(s)){cmd.args(["resume",id]);}
    let mut child=cmd.args(["--skip-git-repo-check","--json","-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(text.as_bytes()).ok()?;
    let out=child.wait_with_output().ok()?;
    if !out.status.success(){return None}
    let mut id=None;
    let mut answer=None;
    for line in out.stdout.split(|c|*c==10){
        let Ok(v)=serde_json::from_slice::<Value>(line) else {continue};
        if v["type"]=="thread.started"{id=v["thread_id"].as_str().filter(|s|valid_id(s)).map(str::to_owned);}
        if v["type"]=="item.completed" && v["item"]["type"]=="agent_message"{
            answer=v["item"]["text"].as_str().map(str::to_owned);
        }
    }
    Some((answer?,id))
}

#[cfg(test)]
mod tests{
    #[test]
    #[ignore]
    fn conversation(){
        let (_,id)=super::run("Remember the word kiwi. Reply OK only. No tools.",None).unwrap();
        let (answer,_)=super::run("What word did I ask you to remember? One word, no tools.",Some(&id.unwrap())).unwrap();
        assert!(answer.to_lowercase().contains("kiwi"),"{answer}");
    }
    #[test]
    #[ignore]
    fn saved_reply(){
        let (_,id)=super::run("Remember the word mango. Reply OK only. No tools.",None).unwrap();
        let t=super::list().into_iter().find(|t|Some(&t.id)==id.as_ref()).unwrap();
        let answer=super::resume(&t,"What word did I ask you to remember? One word, no tools.").unwrap();
        assert!(answer.to_lowercase().contains("mango"));
        let messages=super::read_messages(&t.path,false);
        assert!(messages.last().unwrap().text.to_lowercase().contains("mango"));
    }
}

#[derive(Debug,Clone)]
pub struct Thread {
    pub id:String,
    pub title:String,
    pub path:std::path::PathBuf,
}

fn message(line:&str)->Option<crate::model::ChatMsg>{
    if !line.contains("response_item") || !line.contains("message"){return None}
    let v:Value=serde_json::from_str(line).ok()?;
    let p=&v["payload"];
    if v["type"]!="response_item" || p["type"]!="message"{return None}
    let kind=match p["role"].as_str()? {"user"=>0,"assistant"=>1,_=>return None};
    let mut text=p["content"].as_array()?.iter().filter_map(|x|x["text"].as_str())
        .filter(|s|!s.starts_with("<image ") && !s.starts_with("</image>")).collect::<Vec<_>>().join("\n");
    if kind==0 {
        let t=text.trim();
        if ["<environment_context>","<send_user_message_question_","<skills_instructions>","<turn_aborted>","# AGENTS.md instructions","<permissions instructions>"].iter().any(|s|t.starts_with(s)){return None}
        if let Some((_,body))=t.split_once("## My request:"){text=body.to_string();}
    }
    let text=text.trim().to_string();
    if text.is_empty(){return None}
    Some(crate::model::ChatMsg{kind,text,n:1})
}

fn read_messages(path:&std::path::Path,first:bool)->Vec<crate::model::ChatMsg>{
    use std::io::{BufRead,BufReader,Cursor};
    let Ok(file)=std::fs::File::open(path) else{return vec![]};
    let reader:Box<dyn BufRead>=if path.extension().is_some_and(|s|s=="zst"){
        Box::new(Cursor::new(decode(&std::fs::read(path).unwrap_or_default())))
    }else{Box::new(BufReader::new(file))};
    reader.lines().map_while(Result::ok).filter_map(|l|message(&l))
        .filter(|m|!first || m.kind==0).take(if first{1}else{usize::MAX}).collect()
}

fn list()->Vec<Thread>{
    let root=crate::cstats::codex_dir();
    let mut names=std::collections::HashMap::new();
    for l in std::fs::read_to_string(root.join("session_index.jsonl")).unwrap_or_default().lines(){
        if let Ok(v)=serde_json::from_str::<Value>(l){
            if let (Some(id),Some(title))=(v["id"].as_str(),v["thread_name"].as_str()){names.insert(id.to_string(),title.to_string());}
        }
    }
    let mut paths=vec![];
    crate::cstats::walk(&root.join("sessions"),&mut paths);
    paths.sort_by_cached_key(|p|std::cmp::Reverse(p.metadata().ok().and_then(|m|m.modified().ok())));
    paths.into_iter().filter_map(|path|{
        let file=path.file_name()?.to_str()?.trim_end_matches(".zst").strip_suffix(".jsonl")?;
        let id=file.get(file.len().checked_sub(36)?..)?.to_owned();
        if !valid_id(&id){return None}
        let title=names.remove(&id).or_else(||read_messages(&path,true).pop().map(|m|m.text))?;
        let title=title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
        Some(Thread{id,title,path})
    }).collect()
}
pub fn refresh(){
    spawn("codex-list",||post(Ev::Threads(list())));
}
pub fn load(thread:Thread){
    spawn("codex-history",move||{
        let stamp=thread.path.metadata().ok().map(|m|m.len());
        let msgs=read_messages(&thread.path,false);
        post(Ev::History(thread.id,msgs,stamp));
    });
}

#[test]
#[ignore]
fn history_test(){
    let threads=list();
    assert!(threads.len()>1);
    for t in threads.iter().take(2){
        let m=read_messages(&t.path,false);
        assert!(m.iter().any(|v|v.kind==0));
        assert!(m.iter().any(|v|v.kind==1));
    }
}
