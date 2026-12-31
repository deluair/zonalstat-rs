args <- commandArgs(trailingOnly = TRUE)
n <- file.size(args[1]) / 16
reps <- as.integer(args[2])
runs <- as.integer(args[3])
span <- as.integer(args[4])
data <- readBin(args[1], "double", 2*n, endian = "little")
stopifnot(length(data) == 2*n, n %% span == 0)
groups <- rep(seq_len(n/span), each = span)
x <- split(data[seq_len(n)], groups)
w <- split(data[n + seq_len(n)], groups)
for (run in seq(-1, runs)) {
    mass <- total <- 0
    start <- proc.time()[["elapsed"]]
    for (k in seq_len(reps)) {
        for (i in seq_along(x)) {
            mass <- mass + sum(w[[i]])
            total <- total + sum(x[[i]] * w[[i]])
        }
    }
    elapsed <- proc.time()[["elapsed"]] - start
    if (run > 0) cat(sprintf("%.0f %.17g %.17g\n", elapsed * 1e9, mass, total))
}
