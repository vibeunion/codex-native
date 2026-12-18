fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cnx_tools::multicall::run_office_cli_args(&args)
}
