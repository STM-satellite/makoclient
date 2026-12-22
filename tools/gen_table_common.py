"""What the table generators share."""
import itertools


def by_property(states):
    """The properties a block's value depends on, and one value per combination of them."""
    keys = sorted(states[0][0])
    for key in list(keys):
        rest = [k for k in keys if k != key]
        seen = {}
        if all(seen.setdefault(tuple(p[k] for k in rest), v) == v for p, v in states):
            keys = rest
    values = [sorted({p[k] for p, _ in states}) for k in keys]
    lookup = {tuple(p[k] for k in keys): v for p, v in states}
    described = ";".join(f"{k}:{','.join(v)}" for k, v in zip(keys, values))
    return described, [lookup[combo] for combo in itertools.product(*values)]
