
    if (Array.isArray(node)) {
        return node.map(revive);
    }
    if (node && typeof node === 'object') {
        if (typeof node.__regex__ === 'string') {
            return new RegExp(node.__regex__, node.flags || '');
        }
        for (const key of Object.keys(node)) {
            node[key] = revive(node[key]);
        }
    }
    return node;
