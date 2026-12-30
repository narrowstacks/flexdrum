import ghidra.app.decompiler.*;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.data.*;
import ghidra.program.model.lang.Register;
import ghidra.program.model.listing.*;
import ghidra.program.model.pcode.*;
import ghidra.program.model.symbol.SourceType;
import java.util.*;

// FlexColor.dll 4.0.3 was linked with link-time code generation, which passes `this` and other
// arguments in any register, so the signatures from the mangled names are wrong for many
// functions. For the classes that match the first argument, this reads which registers and stack
// slots each function really uses as input and sets them as its parameters (named in_<register>).
// A caller can pass a register straight through, so it repeats until nothing changes.
public class FixRegisterArgs extends GhidraScript {
    private static final List<String> REGS = List.of("ECX", "EDX", "EAX", "EBX", "ESI", "EDI", "EBP");
    private static final int PASSES = 8;

    @Override
    public void run() throws Exception {
        String only = getScriptArgs()[0];
        DecompInterface d = new DecompInterface();
        d.openProgram(currentProgram);
        List<Function> work = new ArrayList<>();
        for (Function f : currentProgram.getFunctionManager().getFunctions(true)) {
            String cls = f.getParentNamespace().isGlobal() ? "_global" : f.getParentNamespace().getName(true);
            if (!f.isThunk() && !f.isExternal() && cls.matches(only)) work.add(f);
        }
        Map<Address, TreeSet<String>> known = new HashMap<>();
        for (int pass = 1; pass <= PASSES; pass++) {
            int changed = 0;
            for (Function f : work) {
                if (monitor.isCancelled()) return;
                if (fix(d, f, known.computeIfAbsent(f.getEntryPoint(), a -> new TreeSet<>()))) changed++;
            }
            println("pass " + pass + ": changed " + changed + " of " + work.size());
            if (changed == 0) break;
        }
    }

    private boolean fix(DecompInterface d, Function f, TreeSet<String> have) throws Exception {
        DecompileResults r = d.decompileFunction(f, 60, monitor);
        HighFunction h = r == null ? null : r.getHighFunction();
        if (h == null) return false;
        TreeSet<String> in = new TreeSet<>(have);
        int stack = Math.max(0, f.getStackPurgeSize() == Function.UNKNOWN_STACK_DEPTH_CHANGE
            || f.getStackPurgeSize() == Function.INVALID_STACK_DEPTH_CHANGE ? 0 : f.getStackPurgeSize());
        for (Iterator<VarnodeAST> it = h.locRange(); it.hasNext();) {
            VarnodeAST v = it.next();
            if (!v.isInput() || !v.getDescendants().hasNext()) continue;
            if (v.isRegister()) {
                Register reg = currentProgram.getRegister(v.getAddress(), v.getSize());
                if (reg != null && REGS.contains(reg.getBaseRegister().getName())) in.add(reg.getBaseRegister().getName());
            } else if (v.getAddress().isStackAddress() && v.getOffset() >= 4 && v.getOffset() < 0x80) {
                stack = Math.max(stack, (int) v.getOffset() + v.getSize() - 4);
            }
        }
        // A plain __thiscall is already right.
        if (have.isEmpty() && (in.isEmpty() || in.equals(Set.of("ECX")))) return false;
        if (in.equals(have)) return false;
        have.addAll(in);
        List<Variable> params = new ArrayList<>();
        for (String name : REGS) {
            if (!in.contains(name)) continue;
            params.add(new ParameterImpl("in_" + name, Undefined4DataType.dataType,
                new VariableStorage(currentProgram, currentProgram.getRegister(name)), currentProgram));
        }
        for (int off = 0; off < stack; off += 4) {
            params.add(new ParameterImpl("stack_" + (off / 4 + 1), Undefined4DataType.dataType,
                new VariableStorage(currentProgram, off + 4, 4), currentProgram));
        }
        Parameter ret = f.getReturn();
        f.updateFunction(f.getStackPurgeSize() > 0 ? "__stdcall" : "__cdecl",
            new ReturnParameterImpl(ret.getDataType(), ret.getVariableStorage(), currentProgram), params,
            Function.FunctionUpdateType.CUSTOM_STORAGE, true, SourceType.USER_DEFINED);
        return true;
    }
}
