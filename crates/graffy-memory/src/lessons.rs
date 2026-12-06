use crate::{MemoryError, Store};
use graffy_core::journal::wire::ConfirmedLesson;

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
