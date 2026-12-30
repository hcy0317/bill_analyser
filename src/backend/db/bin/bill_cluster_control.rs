//! Operator-only application fencing. Never executes pg_promote or stops hosts.
use bill_analyser_db::runtime_cluster::{
    activate_cluster_node, fence_cluster_node, read_cluster_state, valid_node_id,
};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Help,
    Status,
    Fence(i64),
    Activate { node: String, epoch: i64 },
}
fn parse(args: &[String]) -> Result<Action, &'static str> {
    if args.is_empty() || args == ["--help"] {
        return Ok(Action::Help);
    }
    if args == ["--status"] {
        return Ok(Action::Status);
    }
    let epoch = |value: &str| {
        value
            .parse::<i64>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or("positive expected epoch required")
    };
    if args.len() == 3 && args[0] == "--fence" && args[1] == "--expected-epoch" {
        return Ok(Action::Fence(epoch(&args[2])?));
    }
    if args.len() == 5
        && args[0] == "--activate"
        && valid_node_id(&args[1])
        && args[2] == "--expected-epoch"
        && args[4] == "--old-primary-fenced"
    {
        return Ok(Action::Activate {
            node: args[1].clone(),
            epoch: epoch(&args[3])?,
        });
    }
    Err("expected --status, --fence --expected-epoch N, or --activate NODE --expected-epoch N --old-primary-fenced")
}
#[tokio::main]
async fn main() {
    if run().await.is_err() {
        eprintln!("Cluster operation refused. Check arguments, database availability, epoch and old-primary fencing. No database promotion is performed.");
        std::process::exit(1);
    }
}
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let action =
        parse(&std::env::args().skip(1).collect::<Vec<_>>()).map_err(std::io::Error::other)?;
    if action == Action::Help {
        println!(
            "{}",
            json!({"commands":["--status","--fence --expected-epoch N","--activate NODE --expected-epoch N --old-primary-fenced"],"databaseEnvironment":"BILL_ANALYSER_POSTGRES_URL","runsMigrations":false,"promotesDatabase":false,"fencesPhysicalHost":false,"warning":"Activation requires operator-confirmed old-primary fencing and a database already promoted by the external recovery procedure."})
        );
        return Ok(());
    }
    let url = std::env::var("BILL_ANALYSER_POSTGRES_URL")?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let state = match action {
        Action::Status => read_cluster_state(&pool).await?,
        Action::Fence(epoch) => fence_cluster_node(&pool, epoch).await?,
        Action::Activate { node, epoch } => {
            activate_cluster_node(&pool, &node, epoch, true).await?
        }
        Action::Help => unreachable!(),
    };
    println!("{}", serde_json::to_string(&state)?);
    pool.close().await;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn arguments(value: &str) -> Vec<String> {
        value.split_whitespace().map(str::to_string).collect()
    }
    #[test]
    fn command_requires_explicit_epoch_and_physical_fencing_acknowledgement() {
        assert_eq!(parse(&[]), Ok(Action::Help));
        assert_eq!(parse(&arguments("--help")), Ok(Action::Help));
        assert_eq!(parse(&arguments("--status")), Ok(Action::Status));
        assert_eq!(
            parse(&arguments("--fence --expected-epoch 2")),
            Ok(Action::Fence(2))
        );
        assert_eq!(
            parse(&arguments(
                "--activate primary --expected-epoch 3 --old-primary-fenced"
            )),
            Ok(Action::Activate {
                node: "primary".into(),
                epoch: 3
            })
        );
        for value in [
            "--activate primary --expected-epoch 3",
            "--fence --expected-epoch 0",
            "--activate ../bad --expected-epoch 3 --old-primary-fenced",
            "--promote",
            "--fence --expected-epoch x",
        ] {
            assert!(parse(&arguments(value)).is_err());
        }
    }
}
