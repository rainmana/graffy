use crate::{MemoryError, Store};
use graffy_core::journal::wire::{ConfirmedLesson, ConfirmedRouteLesson};

pub struct LessonSummary {
    pub graph_id: String,
    pub spec_sha256: String,
    pub advice: String,
    pub count: i64,
    pub confirmation_ref: String,
}

impl Store {
    /// Reconfirming the same source event preserves the original receipt.
    pub async fn record_lesson(
        &self,
        lesson: &ConfirmedLesson,
        receipt: &str,
    ) -> Result<bool, MemoryError> {
        let inserted = self.conn.execute(
            "INSERT INTO confirmed_lessons(repair_ref, graph_id, spec_sha256, mode, operation, advice, confirmation_ref)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(repair_ref) DO NOTHING",
            libsql::params![lesson.repair_ref.clone(), lesson.graph_id.clone(), lesson.spec_sha256.clone(), lesson.mode, lesson.operation, lesson.advice.clone(), receipt],
        ).await?;
        Ok(inserted == 1)
    }

    /// One hint per distinct piece of advice, regardless of the number of confirmations.
    pub async fn lessons(
        &self,
        matching: Option<(&str, &str)>,
    ) -> Result<Vec<LessonSummary>, MemoryError> {
        let filter = if matching.is_some() {
            "WHERE graph_id=?1 AND spec_sha256=?2"
        } else {
            ""
        };
        let sql = format!("SELECT graph_id, spec_sha256, advice, count(*), min(confirmation_ref)
            FROM confirmed_lessons {filter} GROUP BY graph_id, spec_sha256, advice ORDER BY graph_id, spec_sha256, advice");
        let mut rows = match matching {
            Some((id, sha)) => self.conn.query(&sql, [id, sha]).await?,
            None => self.conn.query(&sql, ()).await?,
        };
        let mut summaries = Vec::new();
        while let Some(row) = rows.next().await? {
            summaries.push(LessonSummary {
                graph_id: row.get(0)?,
                spec_sha256: row.get(1)?,
                advice: row.get(2)?,
                count: row.get(3)?,
                confirmation_ref: row.get(4)?,
            });
        }
        Ok(summaries)
    }
}

pub struct RouteLesson {
    pub prompt_sha: String,
    pub prior_graph_id: String,
    pub preferred_graph_id: String,
    pub preferred_sha: String,
    pub confirmation_ref: String,
}

impl Store {
    pub async fn record_route_lesson(
        &self,
        lesson: &ConfirmedRouteLesson,
        receipt: &str,
    ) -> Result<bool, MemoryError> {
        let changed = self.conn.execute(
            "INSERT INTO route_lessons(router_sha,prompt_sha,decision_ref,prior_graph_id,preferred_graph_id,preferred_sha,confirmation_ref)
             VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(decision_ref,preferred_graph_id,preferred_sha) DO NOTHING",
            libsql::params![
                lesson.router_spec_sha256.clone(), lesson.prompt_sha256.clone(), lesson.decision_ref.clone(),
                lesson.prior_graph_id.clone(), lesson.preferred_graph_id.clone(), lesson.preferred_spec_sha256.clone(), receipt,
            ]
        ).await?;
        Ok(changed == 1)
    }

    /// For routing, use the newest distinct confirmation for this prompt and router revision.
    /// Validate the target revision after choosing the newest, so a stale lesson cannot revive an older one.
    pub async fn route_lessons(
        &self,
        matching: Option<(&str, &str)>,
    ) -> Result<Vec<RouteLesson>, MemoryError> {
        let select = "SELECT prompt_sha,prior_graph_id,preferred_graph_id,preferred_sha,confirmation_ref FROM route_lessons";
        let mut rows = match matching {
            Some((router, prompt)) => self.conn.query(
                &format!("{select} WHERE router_sha=?1 AND prompt_sha=?2 ORDER BY confirmation_order DESC LIMIT 1"),
                [router, prompt]).await?,
            None => self.conn.query(&format!("{select} ORDER BY confirmation_order DESC"), ()).await?,
        };
        let mut out = Vec::new();
        while let Some(row) = rows.next().await? {
            out.push(RouteLesson {
                prompt_sha: row.get(0)?,
                prior_graph_id: row.get(1)?,
                preferred_graph_id: row.get(2)?,
                preferred_sha: row.get(3)?,
                confirmation_ref: row.get(4)?,
            });
        }
        Ok(out)
    }

    pub async fn route_confirmation(
        &self,
        lesson: &ConfirmedRouteLesson,
    ) -> Result<Option<String>, MemoryError> {
        let mut rows = self.conn.query("SELECT confirmation_ref FROM route_lessons WHERE decision_ref=?1 AND preferred_graph_id=?2 AND preferred_sha=?3",
            [lesson.decision_ref.as_str(), lesson.preferred_graph_id.as_str(), lesson.preferred_spec_sha256.as_str()]).await?;
        Ok(rows.next().await?.map(|row| row.get(0)).transpose()?)
    }
}
