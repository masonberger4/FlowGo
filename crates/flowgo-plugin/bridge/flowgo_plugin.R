# FlowGo's R bridge for plugins.
#
# FlowGo puts this file next to the run's input and names it in the
# environment variable FLOWGO_BRIDGE_R, so a plugin script can write:
#
#   source(Sys.getenv("FLOWGO_BRIDGE_R"))
#   x <- flowgo_input()                  # data frame, one column per parameter
#   k <- as.integer(flowgo_option("k", "10"))
#   flowgo_progress(1, 3)                # optional: shown in FlowGo's status
#   flowgo_output(data.frame(Cluster = labels))
#
# Only base R is used.

flowgo_input <- function() {
  utils::read.csv(Sys.getenv("FLOWGO_INPUT"), check.names = FALSE)
}

flowgo_option <- function(name, default = NA) {
  value <- Sys.getenv(paste0("FLOWGO_OPTION_", toupper(gsub("[^A-Za-z0-9]", "_", name))), unset = NA)
  if (is.na(value)) default else value
}

flowgo_seed <- function() {
  as.integer(Sys.getenv("FLOWGO_SEED", "1"))
}

flowgo_progress <- function(step, of) {
  cat(sprintf("progress %d %d\n", as.integer(step), as.integer(of)))
  flush(stdout())
}

flowgo_output <- function(results) {
  utils::write.csv(as.data.frame(results), Sys.getenv("FLOWGO_OUTPUT"), row.names = FALSE, quote = FALSE)
}
