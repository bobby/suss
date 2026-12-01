# Uncalled yield-helper preparation is not a host-yield control

Actual command FAILS23.005seconds/5,568unchangedinputs at9c2d0512/compiler a46. The intended host-yield call was not inserted because a preparation assertion failed, but the following command was mistakenly launched. The helper exists as an unused frozen source function; the actual polling loop is unchanged. Two Native iterations11/22 execute, status stays0, marker99unreached; Store consumed before tracing. One component,0pass/1fail/3filtered.

The directory label describes intent only. This is another actual failed unchanged polling-harness execution, not execution or failure of the proposed host-yield repair. A separate verified insertion and new command are required.
