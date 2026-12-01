# Concurrent fixture catch syntax failure

The selected test exits101 in8.080s with4,253 unchanged inputs/HEAD at12bc/BCC.
After the delimiter correction, public AOT reaches semantic analysis but rejects
the fixture's catch clause: the supported form is catch :default error, and this
fixture omitted the catch type. No component/runtime/concurrency result exists.
The raw command/log/receipt and complete executed sources remain retained. The
next run corrects only that fixture catch form; production is unchanged.
