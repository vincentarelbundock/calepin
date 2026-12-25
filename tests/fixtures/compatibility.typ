#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#calepin.chunk("python", echo: false, results: "hidden", store-set: "estimate")[```
estimate = 42
print("hidden-marker")
```]

The estimate is #calepin.inline("r", raw("cat(estimate)"), store-get: "estimate").

#calepin.chunk("python", results: "typst")[```
print(f'#table(columns: 2, [Estimate], [{estimate}])')
```]

#calepin.chunk("r", label: "fig-data", fig-caption: [Three points], fig-device-format: "png")[
```r
cat("points", 3, "\n")
plot(1:3)
```
]

See @fig-data.

#calepin.chunk("python3", echo: false)[```
print("kernel-marker")
```]

#calepin.chunk("python", eval: false)[```
raise RuntimeError("disabled")
```]

#calepin.chunk("r", warning: true, error: true)[```
warning("warning-marker")
stop("error-marker")
```]
