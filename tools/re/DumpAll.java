import ghidra.app.script.GhidraScript;
import ghidra.app.decompiler.*;
import ghidra.program.model.listing.*;
import ghidra.program.model.symbol.*;
import java.io.*;
import java.util.*;

public class DumpAll extends GhidraScript {
    @Override
    public void run() throws Exception {
        // Arguments: the output folder, then an optional regex that limits the classes written.
        String outDir = getScriptArgs()[0];
        String only = getScriptArgs().length > 1 ? getScriptArgs()[1] : null;
        DecompInterface d = new DecompInterface();
        DecompileOptions o = new DecompileOptions();
        d.setOptions(o);
        d.openProgram(currentProgram);
        Map<String, PrintWriter> files = new HashMap<>();
        FunctionIterator it = currentProgram.getFunctionManager().getFunctions(true);
        int n = 0;
        while (it.hasNext() && !monitor.isCancelled()) {
            Function f = it.next();
            if (f.isThunk() || f.isExternal()) continue;
            Namespace ns = f.getParentNamespace();
            String cls = (ns == null || ns.isGlobal()) ? "_global" : ns.getName(true).replaceAll("[^A-Za-z0-9_]", "_");
            if (only != null && !cls.matches(only)) continue;
            if (cls.length() > 120) cls = cls.substring(0, 120);
            PrintWriter pw = files.get(cls);
            if (pw == null) {
                pw = new PrintWriter(new FileWriter(outDir + "/" + cls + ".c"));
                files.put(cls, pw);
            }
            DecompileResults r = d.decompileFunction(f, 60, monitor);
            pw.println("// " + f.getEntryPoint() + " " + f.getName(true));
            if (r != null && r.decompileCompleted()) pw.println(r.getDecompiledFunction().getC());
            else pw.println("// decompile failed");
            n++;
            if (n % 1000 == 0) { println("decompiled " + n); for (PrintWriter p : files.values()) p.flush(); }
        }
        for (PrintWriter p : files.values()) p.close();
        println("done " + n);
    }
}
