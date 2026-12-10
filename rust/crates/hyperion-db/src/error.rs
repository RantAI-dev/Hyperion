//! One error type for the database layer. The API maps it to a response code; the messages here
//! never carry SQL or row values.

/// What went wrong below the API.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// The row does not exist, or belongs to another tenant. The two look the same on purpose.
    #[error("not found")]
    NotFound,
    /// A constraint refused the write. The payload is the constraint name.
    #[error("conflict: {0}")]
    Conflict(String),
    /// A list cursor was not one this crate produced.
    #[error("invalid cursor")]
    InvalidCursor,
    /// A list limit was zero or negative. Never clamped silently: the caller asked for nothing.
    #[error("invalid limit")]
    InvalidLimit,
    /// The caller asked for a row that cannot exist. The payload says which rule it broke.
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    /// Anything the driver reported; the cause stays in the source for the log.
    #[error("database error")]
    Sqlx(#[source] sqlx::Error),
    /// Applying migrations failed.
    #[error("migration failed")]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

impl From<sqlx::Error> for DbError {
    fn from(error: sqlx::Error) -> Self {
        if let sqlx::Error::Database(database) = &error {
            match database.kind() {
                sqlx::error::ErrorKind::UniqueViolation => {
                    return Self::Conflict(
                        database
                            .constraint()
                            .unwrap_or("unique_violation")
                            .to_owned(),
                    );
                }
                sqlx::error::ErrorKind::ForeignKeyViolation => return Self::NotFound,
                _ => {}
            }
        }
        Self::Sqlx(error)
    }
}
