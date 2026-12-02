use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use async_graphql::{
    ComplexObject, Context, EmptySubscription, Error, ErrorExtensions, InputObject, MaybeUndefined,
    Object, Result, Schema, SimpleObject,
};
use chrono::{DateTime, Duration, Utc};

use crate::{CommentFixture, IssueFixture, Shared, TeamFixture, WorkflowStateFixture};

pub(crate) type ApiSchema = Schema<Query, Mutation, EmptySubscription>;

pub(crate) struct RequestContext {
    shared: Arc<Shared>,
    gated: AtomicBool,
}

impl RequestContext {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            gated: AtomicBool::new(false),
        }
    }

    async fn gate(&self, field: &str, identifier: Option<&str>) -> Result<()> {
        let barrier = self.shared.barrier.lock().await.clone();
        if let Some(barrier) = barrier
            && barrier.matches(field, identifier)
            && !self.gated.swap(true, Ordering::SeqCst)
        {
            barrier.arrive().await?;
        }
        Ok(())
    }
}

#[derive(Clone, SimpleObject)]
struct WorkflowState {
    id: String,
    name: String,
    #[graphql(name = "type")]
    state_type: String,
    position: f64,
}
impl From<&WorkflowStateFixture> for WorkflowState {
    fn from(s: &WorkflowStateFixture) -> Self {
        Self {
            id: s.id.clone(),
            name: s.name.clone(),
            state_type: s.state_type.clone(),
            position: s.position,
        }
    }
}
#[derive(Clone, SimpleObject)]
struct User {
    id: String,
}
#[derive(Clone, SimpleObject)]
struct Comment {
    body: String,
    created_at: DateTime<Utc>,
    user: Option<User>,
}
impl From<&CommentFixture> for Comment {
    fn from(c: &CommentFixture) -> Self {
        Self {
            body: c.body.clone(),
            created_at: c.created_at,
            user: c.author.as_ref().map(|id| User { id: id.clone() }),
        }
    }
}
#[derive(Clone, SimpleObject)]
struct TeamRef {
    id: String,
    key: String,
}
#[derive(Clone, SimpleObject)]
#[graphql(complex)]
struct Team {
    id: String,
    key: String,
    #[graphql(skip)]
    states: Vec<WorkflowStateFixture>,
}
impl From<&TeamFixture> for Team {
    fn from(t: &TeamFixture) -> Self {
        Self {
            id: t.id.clone(),
            key: t.key.clone(),
            states: t.states.clone(),
        }
    }
}
#[derive(SimpleObject)]
struct StateConnection {
    nodes: Vec<WorkflowState>,
    page_info: PageInfo,
}
#[ComplexObject]
impl Team {
    async fn states(
        &self,
        #[graphql(default = 50)] first: i32,
        after: Option<String>,
    ) -> Result<StateConnection> {
        let (start, end, info) = page(self.states.len(), first, after)?;
        Ok(StateConnection {
            nodes: self.states[start..end]
                .iter()
                .map(WorkflowState::from)
                .collect(),
            page_info: info,
        })
    }
}
#[derive(Clone, SimpleObject)]
#[graphql(complex)]
struct Issue {
    id: String,
    identifier: String,
    title: String,
    description: Option<String>,
    state: WorkflowState,
    team: TeamRef,
    updated_at: DateTime<Utc>,
    #[graphql(skip)]
    comments: Vec<CommentFixture>,
}
impl Issue {
    fn from_fixture(issue: &IssueFixture, teams: &[TeamFixture]) -> Self {
        let team = teams
            .iter()
            .find(|t| t.key == issue.team)
            .expect("fixture team");
        let state = team
            .states
            .iter()
            .find(|s| s.name == issue.state)
            .expect("fixture state");
        Self {
            id: format!("stub:{}", issue.identifier),
            identifier: issue.identifier.clone(),
            title: issue.title.clone(),
            description: issue.description.clone(),
            state: WorkflowState::from(state),
            team: TeamRef {
                id: team.id.clone(),
                key: team.key.clone(),
            },
            updated_at: issue.updated_at,
            comments: issue.comments.clone(),
        }
    }
}
#[derive(SimpleObject)]
struct CommentConnection {
    nodes: Vec<Comment>,
    page_info: PageInfo,
}
fn page(len: usize, first: i32, after: Option<String>) -> Result<(usize, usize, PageInfo)> {
    if !(1..=250).contains(&first) {
        return Err(Error::new("invalid page size"));
    }
    let start = match after {
        None => 0,
        Some(s) => s
            .parse::<usize>()
            .map_err(|_| Error::new("invalid cursor"))?,
    }
    .min(len);
    let end = (start + first as usize).min(len);
    Ok((
        start,
        end,
        PageInfo {
            has_next_page: end < len,
            has_previous_page: start > 0,
            start_cursor: (end > start).then(|| start.to_string()),
            end_cursor: (end > start).then(|| end.to_string()),
        },
    ))
}
#[ComplexObject]
impl Issue {
    async fn comments(
        &self,
        #[graphql(default = 50)] first: i32,
        after: Option<String>,
    ) -> Result<CommentConnection> {
        let mut comments = self.comments.clone();
        comments.sort_by_key(|c| std::cmp::Reverse(c.created_at));
        let (start, end, info) = page(comments.len(), first, after)?;
        Ok(CommentConnection {
            nodes: comments[start..end].iter().map(Comment::from).collect(),
            page_info: info,
        })
    }
}

fn identifier(id: &str) -> &str {
    id.strip_prefix("stub:").unwrap_or(id)
}

fn not_found() -> Error {
    Error::new("Issue not found or not accessible")
        .extend_with(|_, extensions| extensions.set("code", "ENTITY_NOT_FOUND"))
}

#[derive(SimpleObject)]
#[graphql(name = "PageInfo")]
struct PageInfo {
    has_next_page: bool,
    has_previous_page: bool,
    start_cursor: Option<String>,
    end_cursor: Option<String>,
}

#[derive(SimpleObject)]
#[graphql(name = "IssueEdge")]
struct IssueEdge {
    node: Issue,
    cursor: String,
}

#[derive(SimpleObject)]
#[graphql(name = "IssueConnection")]
struct IssueConnection {
    nodes: Vec<Issue>,
    edges: Vec<IssueEdge>,
    page_info: PageInfo,
}

pub(crate) struct Query;

#[Object]
impl Query {
    async fn viewer(&self, ctx: &Context<'_>) -> User {
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        User {
            id: request.shared.data.lock().await.viewer.clone(),
        }
    }
    async fn team(&self, ctx: &Context<'_>, id: String) -> Result<Team> {
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        request.gate("team", None).await?;
        let data = request.shared.data.lock().await;
        data.teams
            .iter()
            .find(|t| t.id == id || t.key == id)
            .map(Team::from)
            .ok_or_else(not_found)
    }
    async fn issue(&self, ctx: &Context<'_>, id: String) -> Result<Issue> {
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        let identifier = identifier(&id);
        request.gate("issue", Some(identifier)).await?;
        let data = request.shared.data.lock().await;
        if !data.visible.contains(identifier) {
            return Err(not_found());
        }
        data.issues
            .get(identifier)
            .map(|i| Issue::from_fixture(i, &data.teams))
            .ok_or_else(not_found)
    }

    async fn issues(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 50)] first: i32,
        after: Option<String>,
    ) -> Result<IssueConnection> {
        if !(1..=250).contains(&first) {
            return Err(Error::new("first must be between 1 and 250"));
        }
        if after
            .as_deref()
            .is_some_and(|v| !crate::synthetic_identifier(v))
        {
            return Err(Error::new("invalid cursor"));
        }
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        request.gate("issues", None).await?;
        let data = request.shared.data.lock().await;
        let visible: Vec<_> = data
            .issues
            .values()
            .filter(|issue| data.visible.contains(&issue.identifier))
            .collect();
        let has_previous_page = visible.iter().any(|issue| {
            after
                .as_ref()
                .is_some_and(|cursor| issue.identifier <= *cursor)
        });
        let mut eligible = visible.into_iter().filter(|issue| {
            after
                .as_ref()
                .is_none_or(|cursor| issue.identifier > *cursor)
        });
        let nodes: Vec<Issue> = eligible
            .by_ref()
            .take(first as usize)
            .map(|i| Issue::from_fixture(i, &data.teams))
            .collect();
        let has_next_page = eligible.next().is_some();
        let edges = nodes
            .iter()
            .map(|node| IssueEdge {
                node: node.clone(),
                cursor: node.identifier.clone(),
            })
            .collect();
        Ok(IssueConnection {
            page_info: PageInfo {
                has_next_page,
                has_previous_page,
                start_cursor: nodes.first().map(|v| v.identifier.clone()),
                end_cursor: nodes.last().map(|v| v.identifier.clone()),
            },
            nodes,
            edges,
        })
    }
}

#[derive(InputObject)]
struct IssueUpdateInput {
    title: Option<String>,
    description: MaybeUndefined<String>,
    state_id: Option<String>,
}

#[derive(SimpleObject)]
struct IssuePayload {
    success: bool,
    issue: Issue,
}

#[derive(InputObject)]
struct IssueCreateInput {
    team_id: String,
    title: String,
    description: Option<String>,
    state_id: Option<String>,
}
#[derive(InputObject)]
struct CommentCreateInput {
    issue_id: String,
    body: String,
}
#[derive(SimpleObject)]
struct CommentPayload {
    success: bool,
    comment: Comment,
}

pub(crate) struct Mutation;

#[Object]
impl Mutation {
    async fn issue_create(
        &self,
        ctx: &Context<'_>,
        input: IssueCreateInput,
    ) -> Result<IssuePayload> {
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        request.gate("issueCreate", None).await?;
        let mut data = request.shared.data.lock().await;
        let team = data
            .teams
            .iter()
            .find(|t| t.id == input.team_id)
            .ok_or_else(not_found)?
            .clone();
        let state = match input.state_id {
            Some(id) => team.states.iter().find(|s| s.id == id),
            None => team.states.iter().find(|s| s.state_type == "unstarted"),
        }
        .ok_or_else(not_found)?;
        let number = data
            .issues
            .keys()
            .filter_map(|id| id.strip_prefix("SYN-")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let mut fixture = IssueFixture::new(format!("SYN-{number}"), input.title);
        fixture.team = team.key;
        fixture.state = state.name.clone();
        fixture.description = input.description;
        let issue = Issue::from_fixture(&fixture, &data.teams);
        data.visible.insert(fixture.identifier.clone());
        data.issues.insert(fixture.identifier.clone(), fixture);
        Ok(IssuePayload {
            success: true,
            issue,
        })
    }
    async fn comment_create(
        &self,
        ctx: &Context<'_>,
        input: CommentCreateInput,
    ) -> Result<CommentPayload> {
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        let id = identifier(&input.issue_id);
        request.gate("commentCreate", Some(id)).await?;
        let mut data = request.shared.data.lock().await;
        if !data.visible.contains(id) {
            return Err(not_found());
        }
        let author = data.viewer.clone();
        let issue = data.issues.get_mut(id).ok_or_else(not_found)?;
        let created_at = Utc::now().max(
            issue
                .comments
                .iter()
                .map(|c| c.created_at + Duration::milliseconds(1))
                .max()
                .unwrap_or(issue.updated_at),
        );
        let fixture = CommentFixture {
            body: input.body,
            created_at,
            author: Some(author),
        };
        let comment = Comment::from(&fixture);
        issue.comments.push(fixture);
        issue.updated_at = created_at;
        Ok(CommentPayload {
            success: true,
            comment,
        })
    }
    async fn issue_update(
        &self,
        ctx: &Context<'_>,
        id: String,
        input: IssueUpdateInput,
    ) -> Result<IssuePayload> {
        let request = ctx.data_unchecked::<Arc<RequestContext>>();
        let identifier = identifier(&id);
        request.gate("issueUpdate", Some(identifier)).await?;
        let mut data = request.shared.data.lock().await;
        if !data.visible.contains(identifier) {
            return Err(not_found());
        }
        let teams = data.teams.clone();
        let issue = data.issues.get_mut(identifier).ok_or_else(not_found)?;
        let next_state = match &input.state_id {
            Some(id) => Some(
                teams
                    .iter()
                    .find(|t| t.key == issue.team)
                    .and_then(|t| t.states.iter().find(|s| s.id == *id))
                    .ok_or_else(not_found)?
                    .name
                    .clone(),
            ),
            None => None,
        };
        let changed =
            input.title.is_some() || !input.description.is_undefined() || next_state.is_some();
        if let Some(state) = next_state {
            issue.state = state;
        }
        if let Some(title) = input.title {
            issue.title = title;
        }
        match input.description {
            MaybeUndefined::Value(description) => issue.description = Some(description),
            MaybeUndefined::Null => issue.description = None,
            MaybeUndefined::Undefined => (),
        }
        if changed {
            issue.updated_at = Utc::now().max(issue.updated_at + Duration::milliseconds(1));
        }
        Ok(IssuePayload {
            success: true,
            issue: Issue::from_fixture(issue, &teams),
        })
    }
}
